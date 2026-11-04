# STRATEGY — 자동 스윙 매매 명세 (정본 · KR/US 계좌 각자)

> 작성 2026-09-14 · 전략 연구 5단 절차 1단(계획). 2단 codex 계획 감사 기록은 §16.
> 근거 등급: **[C]** 논문·원저·법령·규제기관 · **[S]** 실무서·리서치노트·언론 · **[코드]** 현재 코드에서 확인한 값 · **[prior]** 근거 없는 출발값(측정 후 조정) · **[U]** 자체 검증 전 채택 금지.
> 이 문서를 바꾸는 유일한 경로는 `DEVELOPMENT.md` §4 다. 규칙 변경은 월 1회, 아웃오브샘플로만.
> 2026-09-19 개정(대표님 승인): 정답지 v2(`stockbotplan.html`, 커밋 e267414e)가 규칙 정본 — 손실 제한 장치 폐지·자본 = KR/US 계좌 각자·본절 구조 우선. Stock Market Brain 골격(`research/lab/GPT_FEEDBACK/GPT_GOAL/`)은 `[목표]` 태그로 표기하며 미구현이다. 골격의 흐름은 `ARCHITECTURE.md` §1-1.

## 0. 목표와 전제

**대표님 원문**: "시장을 이기기 위해서 최고의 매매 파이프라인 고안하고 국장 미장 동시에 운영하면서 매일 자가발전 · 리스크 감수하며 과감한 시드 투자 및 안정적인 적립식 스윙 매매 · 숨은 꿀종목 및 차트적으로 좋은 종목 선별 → 후보 → 시나리오 → 자리 오면 매수, 아니면 관심종목 → 매일 재평가 · 진짜 좋은 종목은 바로 진입할지 판단 · 단타는 없애는 게 맞다 · 홀딩 1일~1주, 길게 몇 달(가치주) · 매일 07시 KR / 21시 US 자동 스캔→후보→진입, 일요일 매매 회고·포지션·포트폴리오 분석·한 주 전략 계획."

**개인의 엣지 (이 시스템이 먹으려는 것)**

| 엣지 | 근거 | 설계 반영 |
|---|---|---|
| 기관이 못 들어가는 크기 | KR 팩터 전략 손익분기 펀드규모 1.4조원·최대이익 7,500억원(Kim & Park 2019) [C] → 개인 계좌는 가격충격 제약 사실상 0 | 유동성 하한을 "빠져나올 수 있는 곳" 기준으로만(§2), 참여율 1% ADV(§6) |
| 보유기간·집중의 자유 | 기관 강제매도 후 4~12개월 +7.74% 반등(Coval-Stafford 2007) [C] · 모멘텀 3~12개월 지속·12개월 후 반전(Jegadeesh-Titman 1993) [C] | 보유 시간 규칙 없음 — 구조 손절선 사다리(§7, 대표님 2026-10-06) |
| 국장 공개 수급·공시 | 자사주 직접취득+내부자 지분 증가 6개월 +30.56%·1년 +52.80%(KCMI 2023) [C] · 공매도 저잔고+고거래 롱 프리미엄(Boehmer 2010, US) [C] | 데이터 가설 표(§9) |
| 소외주 | 무커버리지 프리미엄 월 알파 0.34%(20개국) [C] · KOSDAQ 62% 무커버리지 [S] | 꿀종목 스크린 "커버리지 없이 펀더멘털 개선"(§3) |

**반증(설계가 반드시 피할 것)**: 적극 매매 개인은 성과 페널티(Barber-Odean 2000) [C] · 대만 개인 총손실 연 GDP 2%·지속 수익 데이트레이더 1% 미만(Barber-Lee-Liu-Odean) [C] · KR 소외주 리포트를 기관에 사전 귀띔(tipping) → 개인→기관 부의 이전(Kim-Park-Park 2013) [C] · 처분효과 t>35(Odean 1998) [C]. 따라서 **단타 폐기, 매매 횟수 최소화, "커버리지가 붙는 순간" 노리기 금지, 손실 회피 목적 추가매수 금지**가 불변식이다.

**정직한 기저율**: 위 문헌 어디에도 "규칙 기반 자동화가 개인 평균과 다른 분포를 만든다"는 증거는 없다. 이 시스템의 엣지 존재는 §11 측정으로만 증명된다. 엣지가 없다는 결론도 정당한 산출물이며, 그때 최선의 행동은 매매 횟수를 줄이는 것이다.

## 1. 자본·장부

| 규칙 | 값 | 근거 |
|---|---|---|
| 장부 | **KR 계좌·US 계좌 완전 독립**(OWN-10 종결 2026-09-20). 각 계좌는 자기 총액(예수금+평가액) + 외부 유입(매월 시드 투입)만 파악해 그 안에서 매매한다. 국장은 미장 잔액을, 미장은 국장 잔액을 모른다. 시장 배분 비율·교차 게이트·합산 NAV·환전 분모 없음, **리스크 규칙은 두 계좌 동일**. 시장 안에서는 칸막이 없음(CORE 별도 원장·3슬리브·장투/집중 레인 전부 폐지). 섀도우 = 시장별 명목자본 1개(목적 = 승률·정합성 판정) | 대표님 원문 2026-09-20: "국장은 미장 계좌에 얼마 있는지 모르고 미장도 국장 계좌에 얼마 있는지 모르고 그냥 서로 독립 … 매달 내가 일정 비율 시드 투입해줄 거니까 각 계좌에. 시스템은 외부 유입 자본 파악하고 전체 시드 파악해서 그 안에서 매매". [코드 현행 = 단일 장부·합산 NAV → PLAN STR-2 로 정렬] |
| 자본 수명 [목표] | `FREE → PLANNED → CONDITIONAL_RESERVE(2·3차 예약금) → DEPLOYED → RELEASING → FREE`. 예약은 **조건부 청구권 3단**: `HARD_RESERVED`(주문·체결 직전, 현금 잠금) / `CONDITIONAL_CLAIM`(조건 충족 시 우선권 — 현금 완전 잠금 아님) / `OPPORTUNISTIC`(남으면 사용). Capital Brain 은 `free cash − hard_reserved` 를 보호하고 conditional claims 의 **동시 발생 stress** 를 계산한다(후보 20개가 전부 2·3차를 예약해 현금이 0 처럼 보이는 상황 방지). 표시 = committed capital · conditional demand · stressed conditional demand · idle deployable cash · capital occupancy time · denied-opportunity cost. 배정은 **saga**(브로커는 트랜잭션 참여자가 아니므로 2PC 가 아님, GPT 4차 §4): `REQUESTED → PREPARED(청구권 검사·가예약) → SUBMITTING → BROKER_ACK | PARTIAL | REJECT | UNKNOWN → COMMITTED | RELEASED | RECOVERY_LOCK`. **UNKNOWN 이면 예약 해제 금지**, 부분 체결은 filled 분만 DEPLOYED 로 전환, 나머지는 PREPARED 유지 또는 만료 해제 — 여러 전략이 같은 틱에 자본을 요청해도 이중 배정이 구조적으로 불가(반증 검증 "부분 체결·취소 중 자본 중복 배정 0" 의 구현 근거). 좋은 기회가 없을 때 현금은 정상 포지션 | Brain `12_CAPITAL_PORTFOLIO` · 정답지 v2 "2·3차 예약금 잠금"(= HARD_RESERVED 는 체결 직전만) · GPT 2차 감사 §8 |
| 자본 SSOT | 토스 실계좌 예수금 + 보유 평가액을 **시장별 계좌 NAV**(KR KRW · US USD)로 각각 본다(원화 환산 합계는 표시용). 일별 GET 샘플(`toss_pnl_samples`) [코드] · 일 1회 `capital_snapshot.v2`(NAV = 예수금 + USD 예수금 환산 + 보유 평가 — 보유는 포지션에서, 미장 보유도 환산. 2026-09-27 이전 v1 점은 미장 보유 미포함 — 리드 2026-10-11: v1 행 보존, 데스크는 '미장 보유 미포함(v1)' 으로 구분 표시[데스크 미구현]) + 명목자본 괴리 `/api/capital` [코드 STR-1] | shadow 명목자본(현 2,000만원 자본곡선)은 **그대로 사이징 분모**다(대표님 2026-09-15). 실계좌 NAV 는 읽기·표시·대조 전용 → 교체는 PLAN STR-1 잔여 |
| 입금 사건 | 예수금이 매매 외 사유로 증가 → `CAPITAL_DEPOSIT` 원장 1건. 분배 규칙 없음(입금된 계좌의 가용 현금). **입금·출금은 자본곡선·고점(HWM)·P&L 에서 flow-adjusted(시간가중)** — 적립금이 수익으로 잡혀 DD 가 낮아지는 오류 금지. [코드 = 원장까지. 전일 스냅샷 대비 순입금(결제일 기준 매매 정산 차감)으로 `CAPITAL_DEPOSIT`/`CAPITAL_WITHDRAWAL` 1건, 결제일 결측이면 판정 보류. **자본곡선 flow 조정은 미구현** → STR-1 잔여] | 대표님 "월에 적립식으로" |
| 섀도우 분모 | 시장별 명목자본 1개씩(KR KRW · US USD). 시장 안의 게이트·한도는 자기 계좌 자본만 본다. 환율은 표시·대조 전용 | 대표님 2026-09-19. [코드 현행 = 합산 NAV(KRW) 분모: `portfolio/capital_accounting.compose_shadow_nav_krw` · KR `shadow_lifecycle.apply_us_side` 오버레이 · US `UsEntryRiskGate` 가 `us_sizing_equity_usd`(NAV×0.30/FX) 소비 → **폐기 대상**, PLAN STR-2] |
| 시장 배분 | 없음 — 각 계좌에 대표님이 넣은 자본이 그 시장의 상한. 7:3 목표·밴드 55~85%·`market_band` 곱수는 폐지 | 대표님 2026-09-19. [코드 = US 사이징 분모 NAV×0.30/FX → STR-2 로 제거] |
| 현금 | 운영 버퍼(다음 주 예상 진입 예산)만 남기고 가동. dry powder 보유 금지(AQR Hold-the-Dip 196변형 유의 0) [C] | 대표님 "남는 금액 너무 많아지면 기회비용" |
| 레버리지 | 1.0 고정. 신용·미수 0 | 버핏 1.64배 전제 3개(음의 조달비용·콜 불가·영구자본) 전부 부재 [C] |
| 지평 태그 | **없음**(2026-10-06 폐지). 단타 진입이든 스윙 진입이든 같은 관리(§7) — 오래 들고 가는 것은 관리의 결과 | 대표님 2026-10-06 "장투도 하나의 포지션관리" |
| 승격/강등 | **없음**(2026-10-06 폐지, §7-2). 손실 중 "장투로 전환"은 여전히 금지 — 손절선·X 가 그대로 청산한다 | 손실 단타→스윙 전환 금지 원칙 승계 |

- **자본 예약 terminal [코드 `stock-position::capital`]**: 예약은 `COMMITTED / RELEASED / EXPIRED` 중 하나로만 끝난다. `EXPIRED` = 예약 TTL(주문 deadline) 경과로 자본이 자동 반환된 상태이며 주문 상태가 아니다(집행 §14 의 `PENDING_CANCEL`·`CANCELLED` 와 별개 축; 대표님 결정 2026-09-23).

## 2. 유니버스·데이터 품질

| 항목 | KR | US |
|---|---|---|
| 시총 하한 | **500억 KRW**(정민님 2026-10-12 14:1x — R2-b: 1,000억 밑에서 선정력이 떨어진다는 근거 없음, 시총은 근사; 작은 구간은 표본이 적어 '같다'의 입증은 아님) [코드 `stock_strategy::universe` `GATE_MIN_MARKET_CAP_KRW` · 다음 릴리스]. **매수 관문과 비교 기준은 다르다**: 위 500억은 매수 관문(§2 universe gate)이고, 유동성 하한 재교정 코호트(기록용·X-1 정규장 하한, `MIN_MARKET_CAP_KRW`)와 S04 등급 RS·팩터 비교 풀(`derive_grade::KR_MIN_MARKET_CAP_KRW`)은 비교 기준이라 1,000억 그대로(리드 46 2026-10-12). 관문 거부 증거에 규칙 id `kr_universe.cap-500eok.liquidity-10eok-mean20.2026-10-13` 이 실린다 | 3억 USD — 시총 = NASDAQ 스크리너(약관 금지, `docs/research/2026-10-18-source-terms-addendum.md` C6)에서 T4.12 전환(설치 때 대조 통과) 뒤 SEC dei 주식수 × KIS 가격, as-of 세션 기준 [코드 `stock_strategy::us_universe`] |
| 유동성 하한 | **고정 10억**(정민님 2026-10-12 14:0x — 10~50억 구간도 선정력이 떨어지지 않음·주문 비중 작음, R2 `docs/research/2026-10-12-r1-r2-surge-watchlist/RESULTS.md`; 넓히기만 방향) — 판정 = 기준 세션까지 **직전 20개 완료 세션의 공식 거래대금 평균**(KRX `ACC_TRDVAL`, 정민님 2026-10-13 05:0x — 급등 전날 거래가 마른 종목이 하루 대금으로 빠지던 것(10-12 급등 13종목 중 9종목)을 고침, 리뷰 A A3-1; 판정 시각에 알 수 있던 세션만; 20세션 중 값이 있는 세션이 n개면 n ≥ 5 일 때 그 n세션 평균으로 판정하고(신규 상장주, 리드 46 2026-10-13) 판정마다 `TURNOVER_MEAN_N:n` 을 남김, n < 5 면 `TURNOVER_HISTORY_SHORT:n` 으로 판정 보류, 장중 MOM 신호도 같은 관문) [코드 `universe_gate.rs` `mean_turnover`]. 그 전에는 하루 대금이었다. R2 는 20세션 평균으로 쟀다: 2026-10-08 보통주 2,494 중 하루 ≥ 10억 805 · 20일 평균 ≥ 10억 902(둘 다 743·하루만 62·평균만 159). 옛 재교정(분위 0.6513, 클램프 [10억, 50억], 2026-09 실값 28.07억)은 기록용으로만 계산 [코드 `stock_strategy::universe` `OWNER_FIXED_FLOOR_KRW` · 다음 릴리스] · §5-1 X-1 장중 누적 거래대금 하한은 이 값이 아니다(2026-10-05 부터 정규장 기준 자체 재교정 `stock_strategy::x1_floor`, 그대로) · lake 셋업 사실 게시 바닥도 10억(`setup_facts::facts_floor`, `scan_setup` 1.4.0) | 20세션 평균 **공식** 거래대금 ≥ 1,000만 USD — 봉이 아니라 세션 기준 평균: 원천이 무체결로 밝힌 세션(무체결 표지, 또는 거래량 0·거래대금 없는 봉) = 0 (대표님·리드 2026-10-05). 봉도 표지도 없는 세션·체결이 있는데 공식 거래대금이 없는 봉(`close × volume` 대용)은 0도 대용도 아니고 평균에서 빠진다 — 20세션 중 값이 있는 세션이 n개면 n ≥ 5 일 때 그 n세션 평균으로 판정하고 판정마다 `TURNOVER_MEAN_N:n` 을 남김, n < 5 면 `TURNOVER_HISTORY_SHORT:n` 으로 판정 보류(`NOT_READY`, 통과 아님) — 국장과 같은 규칙(정민님 2026-10-13 05:0x 국장·미장 둘 다, 신규 상장주 리드 46). 월간 유니버스 파일(규칙 `us_liquidity_floor.v2`, 멤버마다 `adv_sessions`=n)과 러너 관문이 같은 정의를 읽는다; v1(2026-10-05~10-13, 20세션 전부 요구)로 만든 판에는 20세션 미만 신규 상장이 없어 첫 v2 빌드 전까지 러너에 들어오지 못한다 [코드 `stock_strategy::us_universe` `us_floors`] |
| 구성·갱신 | 일봉이 있는 전 종목(`LAKE_D1`) + 발견 신호마다 §2 게이트 [코드 `universe_gate.rs`]. 유니버스 멤버는 회사 주식이다 — 배포 때 KR 심볼 마스터가 그 종목의 마지막 일봉 시점에 ETF·ETN 으로 밝힌 종목은 원천 목록에 있어도 빠지고(`NOT_COMMON:ETF`·`NOT_COMMON:ETN`), 리츠·인프라펀드·예탁증권(KDR)·외국주·투자회사(KIS 마스터 그룹 RT·IF·DR·FS·MF → 종류 `REIT`·`INFRA_FUND`·`DR`·`FOREIGN_SHARE`·`INVESTMENT_COMPANY`)는 지금처럼 멤버로 두고 종류별로 `MEMBER_CLASS:<종류>` 를 배포 보고에 남긴다 — 기록이지 게이트가 아니다(측정에서 따로 셀 수 있게). 종류를 읽지 못한 종목은 `CLASS_NOT_READ:<사유>` 로 남기고 멤버로 둔다(리드 46 2026-10-13) [코드 `deploy.rs` `kr_class_rule` · 종류 원천 `kis_sector_master.py` `KR_ETP_GROUP_CLASSES` → `kr_etp_master.json` → `stock-migrate symbols bootstrap`] | 상장 마스터(NASDAQ Symbol Directory 보통주) 중 NASDAQ·NYSE·AMEX 상장 + 위 두 하한 — **월 1회 판본** `US_LIQUIDITY_FLOOR@<valid_from>.json`(근거 Parquet 동봉, 판본 전부 보존·덮어쓰기 없음, 135 종목 레거시 목록 대체, 대표님 2026-10-05) [코드 `stock-host` `us_universe` · bin `us-universe`] · 발견 신호마다 같은 두 하한 [코드 `us_universe_gate.rs`] · 보유 lot 종목은 판본에서 빠져도 배포에 남는다 [코드 `deploy.rs` `keep_held`] |
| 하한의 의미 | "들어갈 수 있는가"가 아니라 **"참여율 1% 로 5거래일 안에 나올 수 있는가"**. 포지션 notional ≤ ADV × 1% × 5 | 시장충격 √법칙: 참여율 1% 에서 충격은 가격 노이즈에 묻힘(R² ≈ 2.5×10⁻³) [C] |
| 종목 상태 | 거래정지·관리·투자위험·경고·정리매매 HARD 제외 [코드] | 동일 |
| 잡주 하드 거르개(1차 필터, 2026-10-18) | **J1–J8 중 하나라도 성립하면 그 종목은 발견·관찰 요청·진입이 없다**(정민님 10-18 #1 — 10-13 '거르개는 기록만'의 유일한 예외, 등급 무관; 발견 뒤 잡주가 된 후보의 진입도 막음 — 리드 10-18). J1 최근 두 회계연도 연속 적자(영업이익 또는 영업현금흐름 ≤ 0) ∧ 최근 연도 매출 YoY < 20 % · J2 자본잠식(자본총계 < 자본금) · J3 24개월 유증·CB·BW·EB 결정 ≥ 3건 또는 상장주식수 24개월 +30 % · J4 12개월 관리·투자위험·투자경고·불성실공시법인 지정 · J5 24개월 감사의견 한정·부적정·거절 · J6 24개월 최대주주 변경 ≥ 2건 · J7 756세션 낙폭 ≤ −54.3 % ∧ 최근 연간 영업이익이 전년보다 나아지지 않음 · J8 스팩 [U] — 종가 < 1,000원(동전주)은 판정은 하되 거르지 않고 기록만 남긴다(`JUNK_PENNY_RECORDED{as_of=…}`, G2 감사 L7 2026-10-18 — `rust/stock-host/src/composition/junk_filter.rs:17`·`:353`). 소형 성장주(매출 +20 % 이상)는 J1 을 통과한다. 판정하지 못한 규칙은 통과로도 탈락으로도 세지 않고 원인을 남긴다. 보유 lot 은 이 거르개로 청산하지 않는다 [코드 생산 `rust/stock-analysis/src/junk.rs:63` `JUNK_RULE` junk.2026-10-18.1 · 문턱 `junk.rs:90`–`:119` · J7 `rust/stock-analysis/src/selection.rs:539` `D3F_DD_BOUND` · 판정 `rust/stock-host/src/composition/junk_filter.rs:319` `judge` · 진입 관문 gate 행 `g12j`(gate.toml:501) · 설계 `plan/impl/FLOW-1018.md` §1-1] | 같은 규칙, 미장 원천: J2 = 자본 ≤ 0 ∧ 영업손실(자사주 매입으로 생긴 음의 자본은 통과) · J3 = dei 주식수 1년 +20 % 또는 지분 공모 서식 3건 이상 ∧ 24개월 +10 % · J4 = 8-K 3.01 미달 통지 · J5 = 8-K 4.02 · J6 = 8-K 5.01 ≥ 1건 · J8 = SIC 6770·'Acquisition Corp' 스팩(종가 $1 미만은 KR 과 같이 기록만). 원천 활성화 전에는 J3·J4·J6 대부분이 판정 불가로 남는다(데이터 공백이지 규칙 차이가 아님, 원인 코드로 드러냄) |
| 데이터 품질 | STALE/CORRUPT 병렬 판정, 둘 다 보고, dirty 심볼 scout 제외 [코드] | US 일봉 = KIS 원가(HHDFS76240000) + 기업행위 조정으로 재구축(T4.11) — yfinance 이관 행(Yahoo 약관이 자동 수집 금지, 부록 Y)은 대조 통과 전까지만 읽고 구조적 WARN [코드] |
| 생존편향 | 백테스트·리플레이 유니버스는 **상장폐지 종목 포함**, 유동성 필터는 거래 시점 기준 [S]. 2026 당국 저가·부실주 약 150사 상장폐지 예고 [S] → 소외 소형주 유니버스의 구조적 리스크로 명시 | 동일 |
| 공매도 데이터 단절 | 금지 4구간(2008-10~2009-05·2011-08~2011-11·2020-03~2021-05·2023-11~2025-03)은 결측이 아니라 레짐 더미 [C] | 해당 없음 |
| 종목 식별·기업 행위 [목표] | 전략은 ticker 문자열이 아니라 **영구 `instrument_id`** 를 소비. venue_symbol 이력 · 상장/상폐 · 액면 분할/병합 · 배당 · 합병/분할 · 사명 변경 · 달력 revision · raw/adjusted 가격 정책을 provenance 와 함께 보존(백테스트 유니버스 = 상폐 포함, §2 생존편향 행과 결합). **4분리**: raw market event / adjustment factor / 전략 관점 가격 정책 / 회계상 현금·수량 변동 — 분할은 차트와 수량·취득단가 모두, 배당은 조정 차트와 실제 현금 이벤트를 따로, Golden Tape 에 둘 다 | 동일 — US 기업행위: 분할 = KIS MODP=1 대조 확인 → 검토 CSV → `commit_fact_check_actions`(사람 검토 뒤 장부, T4.11) · 배당 = 허용 원천 없음(독자는 자본 행위만 — 총수익 계열 없음) · 8-K 5.03 정관 변경으로 역분할 잡기 = 미배선 · Massive 수집 중단(약관 불명확, `docs/research/2026-10-18-source-terms-addendum.md` C4 — 919974015), 장부 행 massive_ca 28,709 보관(삭제 = 정민님 결정) · GPT 4차 §12 |

## 3. 스캔 전략 (후보 생성)

**원칙**: Scanner Core 는 **전략의 내부 의미론을 모른다**(하드코딩하지 않는다) — 활성화된 전략 플러그인을 실행해 Hit 를 모으고 Candidate Registry 에 넘길 뿐이며, 어느 자리를 사고 어디서 자를지는 Hit 한 전략의 Scenario Factory 가 정한다(§3-5 패키지 계약). 점수 통합은 전체 평균 금지 — **부착된 플레이북이 선언한 축만** available-weight 로 통합한다(§3-3 · 구 family 대표 점수는 생산자 부재로 STR-17 에서 폐기 [코드]). **하드 게이트 → 점수 → 등급 → 등급별 접근** 순서이며 단일 점수로 판단하지 않는다(aibrain PIPELINE).

### 3-1. 후보 소스 4갈래 (태그 분리 저장 = 어느 소스가 돈을 버는지 측정)

| 소스 태그 | 정의 | 진입 대기 라벨 |
|---|---|---|
| `CHART_SETUP` | 엔진 ENTRY_SETUP 24종(VCP·컵핸들·플래그·쌍바닥·역H&S·모멘텀 돌파·BB/TTM 스퀴즈 등 → SWING_BREAKOUT / 볼륨 드라이업·52주 눌림·과매도 반전 → SWING_PULLBACK_BUY / 대금 급증 → SWING_TREND_FOLLOW / 갭다운 리클레임 → EVENT_GAP_FILL) [코드 engine_registry] | BREAKOUT_WAIT · SUPPORT_WAIT · RETEST_WAIT · REVERSAL_CONFIRM_WAIT |
| `SCREENER` | 검색식 유지 12종: SWING_QUALITY · SEPA_STAGE2 · MEGA_MULTIDAY(+NEAR 2) · PULLBACK_MOMENTUM_LEADER · THEME_LEADER · LIMIT_UP_IMMINENT · SUPPLY_LEADER · SHORT_SQUEEZE_SETUP · EARNINGS_SURPRISE_DRIFT · 52W_HIGH_LEADER · SECTOR_ROTATION_LEADER. **폐기 2종**: DAY_SCALP_VOLATILITY · CLOSE_BET_WHIPLASH(단타) | 검색식별 [코드 screeners.py — 폐기 2종 **삭제 완료** 2026-09-15 STR-3, `SCREENER_TAGS` 13종] |
| `HIDDEN_GEM` | 꿀종목 4조건 교집합(3-2) | SUPPORT_WAIT 또는 즉시 스타터(§5-2) |
| `WATCHLIST` | 전일 유효 시나리오 잔존·수동 등록. [목표: Candidate Registry 의 WATCHLIST 수명 — Candidate = 살아 있는 Opportunity 인스턴스(`symbol + candidate_id` + 발화 전략·Scenario 참조, thesis 는 플레이북 필드), `WATCHLIST ⇄ CANDIDATE → POSITION`, 포지션 종료 후 논지 유효하면 WATCHLIST 복귀. 후보 파일은 Registry 의 export 스냅샷] | 원 시나리오 라벨 |
| `THEME_SCREEN` [목표] | **테마 검색식 = 유니버스 입력**(§3-6): 시장 맵·taxonomy 에서 `해양+우주`, `AI 인프라 ∧ 시총 < 1조 ∧ RS 상위` 같은 집합 연산으로 뽑은 종목 집합을 Scanner Core 에 Universe 로 넣는다. 플레이북·채점·등급·HARD_GATE 는 **무변경** — 검색이 종목을 고르고, 스캔이 자리를 고른다. **역할 = OPTIONAL capability/context 기본**(대표님 2026-09-20): 전역 REQUIRED 게이트가 아니며 테마 데이터가 없어도 구조형 Weapon 을 NA 처리하지 않는다 — 특정 Weapon 이 Identity 상 필수일 때만 그 패키지 선언 + Validation 근거로 required 승격. 태그를 분리 저장해 어느 테마 유니버스가 돈을 버는지 §11 로 측정(U15) | 원 시나리오 라벨(발화한 플레이북이 정함) |

- **2026-10-18 — 스토리 점수 · 결합 점수 · 목록**(정민님 10-18 #3, 설계·구현 = `plan/impl/FLOW-1018.md` §1-3): 후보 점수 = **C = w·S + (1 − w)·P** — P = 플레이북 카드 점수, S = 가격에서 나오지 않는 정보의 스토리 점수(실적 성장 · 실적 서프라이즈 · 촉매 공시 · 뉴스 어조(호재·악재가 평소보다 많은가 — 건수 급증만으로는 판단하지 않음, 정민님 10-18 ②) · 테마 주도 · 큰손 수급 · 현금 품질 · 자사주·내부자 · 악재 없음, 맥락별 가중), w = 돌파·모멘텀 0.35 · 추세 눌림 0.30 · 반전·가치 0.45 · 이벤트 0.50 [U]. 스토리 커버리지 < 0.5 면 C = P(기록만) [코드 `rust/stock-strategy/src/playbook/story.rs:49` `STORY_RULE` story.2026-10-18.3 · 커버리지 `story.rs:53` · w `story.rs:245` · 뉴스 어조 = 생산자 `stock-analysis` `news_tone::RULE` 의 판만 읽는다(`story.rs:68` `NEWS_TONE_RULE_CODE`, 다른 판의 수 = `NEWS_TONE_RULE_OTHER`) · 결합 `rust/stock-strategy/src/playbook/score.rs:1633` `score_combined`]. 목록 = 관심(데스크 원장 — 매매 효과 없음, 수집 대상) · 워치(시나리오 준비 ∧ 진입 대기) · 오늘 후보(오늘 무장·발화·주문) — 기계 상태에서 유도한 표시 사실이고 1차 필터를 통과한 종목만 오른다 [코드 `rust/stock-host/src/composition/candidate_lists.rs:129` `List`(워치 · 오늘 후보 — 관심은 데스크 원장) · 1차 필터 `:507` `first_filter`, runtime.sqlite 세대 28].

검색식은 현재 **측정축(family={}·trade-inert)** 이며 단독으로 큐 적재 불가 [코드]. 랭킹 가중은 forward 유의(§11) 후에만. 실측: "꿀종목" 검색식 5종이 11일 중 9일 0발화 — 근본 = RS provider self-sourcing 파싱 실패 [코드 `krx_rs_provider.py`] → **RS 맵 복원이 스캔 슬라이스 선행 조건**(PLAN DAT-2 와 동근).

### 3-2. 꿀종목(HIDDEN_GEM) 정의 — 측정 가능한 4조건

> **2026-10-07 대체됨 — §3-2a.** 아래 4조건은 신규 진입·선정 조건으로 쓰지 않는다(①품질 ∧ ④차트 근사가 측정에서 효과 없음, §7-2). 기록과 레거시 대조용으로 남긴다.

| 조건 | 판정 | 데이터 | 근거 |
|---|---|---|---|
| ① 품질 | 영업이익·영업현금흐름 양수 ∧ 순차입금/자본 < 1 ∧ (분기 EPS YoY ≥ +25% 또는 ROE ≥ 17%) | KIS 재무 5종·DART TTM [코드] | Minervini Business 축 [S] · 비용 반영 후 수익성 팩터 우세(Kim & Park) [C] |
| ② 소외 | 최근 6개월 증권사 리포트 0건 ∧ 기관 보유 낮음(외국인·기관 합산 보유율 하위 절반) | 리포트 인박스·KIS 투자자 보유 | 무커버리지 프리미엄 [C]. **"커버리지가 계속 없는 채 개선"** 만 노린다(tipping 반증) [C] |
| ③ 촉매 | 최근 60일 안에 하나 이상: 자사주 **직접취득** 공시(취득 완료 기한 3개월 = 관측 창) [C] · 내부자 순매수 · 외국인/기관 순매수 streak ≥ 5일 · 실적 서프라이즈 | DART·KIS 수급·kr_earnings_calendar | KCMI 2023 [C] · 수급 종목 단면 예측력은 **[U]** |
| ④ 차트 | 장기 베이스(≥ 8주 박스) 후 구조 전환: 50>150>200 정배열 진입 또는 200일선 상향 전환, 52주 고점 −25% 이내, 거래량 드라이업→확대. **대표님 확정 2026-09-27 — 판정 규칙 = 레거시 그대로(완료 일봉만)**: ⓐ 추세 템플릿(`stockbot/strategies/signals/specialists/trend_template.py` `TrendTemplateParams`) 중 SMA50 > SMA150 > SMA200 정배열 ∧ SMA200 상승(22거래일 전 SMA200 보다 큼) ∧ 종가가 52주(252거래일) 고가의 −25% 이내 ∧ ⓑ 박스 = 사각형 베이스(`rectangle_breakout.py` `RectangleParams`, 최근 `base_window` 80거래일에서 스윙 고점·저점 레일 각 ≥ 2 · 폭 4~35% · 고저 교대 — 돌파 확인은 요구하지 않음). 252봉 전은 판정 불가 | 일봉 원장 | 채점표 블록① [S] · 규칙 = 레거시 [코드] |

등급: 4조건 전부 = **A**, 3조건 = **B**(무엇이 바뀌면 A 인지 1줄 필수), 그 외 = C(목록에서 치움). 정본이 기준을 정하지 않았던 부분은 아래 "정민님 위임 결정 2026-10-21" 정의로 판정한다 [코드 `stock_strategy::accumulate` 모듈 문서 — 같은 표] — 입력이 없으면 그 종목의 판정 불가 사유에 **어떤 입력이 없는지**를 적고, 등급은 판정 불가 조건이 결과를 바꿀 수 없을 때만 게시한다. 자사주 취득이라도 **임직원 인센티브 목적·신탁취득+내부자 지분 감소**는 촉매 불인정 [C].

**정민님 위임 결정 2026-10-21** ("결정항목 너가 조사해서 채워" — 그때까지는 모든 해석이 같은 답일 때만 판정했다):

| 항목 | 결정 | 근거·출처 |
|---|---|---|
| ① 순차입금 | 총차입금(단기차입금·유동성장기차입금·장기차입금·사채·유동성사채) **+ 리스부채(유동·비유동)** − 현금및현금성자산 − 단기금융상품, 분모 = 자본총계 | 국내 신용평가 3사 총차입금 정의(K-IFRS 1116 시행 2019 이후 리스부채 포함)·증권사 순차입금비율 관행. 단기금융상품 미보고 = 0(순차입금을 키우는 쪽). 차입금은 DART 표준 계정 id 값(회사 고유 계정 미독 — 하한) |
| ① ROE | 지배주주 순이익(최근 4분기) / 평균 지배주주지분, 평균 = (기말 + 1년 전 같은 시점)/2 | FnGuide·증권사 ROE(지배) 관행, 분자 12개월과 같은 구간의 양 끝 평균. 분기·반기는 전년 같은 정기보고서의 기말 자본. 별도 재무제표는 지배 = 전체 |
| ② 리포트 0건 | 커버리지 = 투자의견(목표가)을 낸 증권사 리포트, 센서스 = KIS 종목투자의견 원장(`FHKST663300C0`) 조회 구간(200일) | 컨센서스 집계의 커버리지 수도 의견 낸 증권사. 대표님 인박스는 부재의 증거 아님. 응답 100행 상한은 리포트가 있는 종목만 자름(이미 미충족) |
| ② 기관 보유율 | 정의 유지(외국인·기관 합산 보유율 하위 절반) | 종목별 기관 보유율의 공개 일별 원천이 없음 → 입력 없음 사유로 판정 불가. **그래서 국장 ②는 충족이 나올 수 없고 A·B 등급도 없다**(원천이 생기면 바로 판정) — 외국인만으로 바꾸면 전략 의미가 바뀌어 하지 않음 |
| ③ 자사주 관측 창 | 취득 기간 안: 판정일 ≤ 공시된 취득 종료일(미기재 = 공시일 + 3개월). 목적에 임직원 보상 문구가 있으면 불인정, 그 외 목적은 인정 | 위 괄호 "취득 완료 기한 3개월 = 관측 창" 그대로(회사가 장에서 실제로 사는 기간) · 직접취득 결정 후 3개월 안 취득(자본시장법 시행령 §176의2) |
| ③ 외국인/기관 streak | 어느 한쪽이라도 5거래일 연속 순매수(수량 > 0). 창(60일) 안 세션을 하나라도 포함한 연속이면 창 밖에서 시작한 날도 길이에 넣는다 | "/" = 또는. 소형주에는 동반 매수가 드묾(레거시 `combined_streak` 동반 조건은 포함됨). 연속은 세션 연속이라는 사실이라 창 경계에서 끊지 않음 |
| ③ 내부자 순매수 | 임원·주요주주 소유보고 중 장내매수 − 장내매도 수량 > 0(증여·상속·스톡옵션 행사·신주 배정 제외) | 내부자 거래 연구 표준(Lakonishok–Lee 2001, Cohen–Malloy–Pomorski 2012). DART `elestock` 은 사유 없이 증감만 줌 → 창 안 보고가 있으면 "변동 사유별 수량 미수집" 판정 불가(보고서 원문 변동 사유 표 수집이 남은 일) |
| ③ 실적 서프라이즈 | 잠정·확정 실적 영업이익이 발표 전 마지막 컨센서스 대비 +10% 이상 | 국내 증권가 관행(컨센서스 ±10% = 어닝 서프라이즈/쇼크), 컨센서스는 발표 전 저장분만(PIT). 실적 컨센서스 저장 원천이 아직 없음(KIS 투자의견은 목표가뿐) → 발표마다 "발표 전 컨센서스 없음" |

### 3-2a. 선정 품질 축 — 차트 핵심 + 재무 거르개 (대표님 승인 2026-10-07)

측정 근거 = `docs/research/2026-10-06-acc-factor-search/README.md`(국장, 기술 단계 2011~ · 재무 단계 2019-07~, 봉인 2024-10~ 1회). 재무는 **고르는 축이 아니라 거르는 축**
일 때만 값이 있었다 — 가치 + 조용한 차트(추세 없이)는 학습 1위였지만 봉인에서 추세 템플릿 단독에도 못 미쳤고, 두 구간 모두에서
버틴 것은 차트 핵심 위의 재무 필터였다.

| 축 | 정의(완료 일봉·공개일 ≤ 판정일인 최신 **연간** 재무, 연결 우선) |
|---|---|
| 차트 핵심 | `near_high` = 종가 / 252일 고가 · `trend_tpl` = SMA50 > SMA150 > SMA200 ∧ SMA200 22일 상승 ∧ 52주 고가 −25 % 이내 |
| 재무 거르개 | `cash_quality` = 영업현금흐름 > 0 ∧ 영업이익 > 0 · `earn_yield` = EPS / 종가(높을수록) |
| 후보 규칙 | ⓐ `near_high + trend_tpl + cash_quality` 단면 백분위 평균 상위 10 % · ⓑ `near_high + earn_yield` 상위 10 % |

- 측정값(재무 단계 구간, 비용 왕복 0.45 % 차감, 모집단 동일가중 대비 6개월 초과): ⓐ 학습 +4.3%p(t 4.75) · 봉인 +13.8%p · 12개월
  +7.2%p, ⓑ 학습 +3.9%p(t 4.12) · 봉인 +12.0%p · 12개월 +12.5%p. 같은 구간 추세 템플릿 단독 = 학습 +3.4%p · 봉인 +9.6%p.
  학습 구간 5년·시험 수 2,088·봉인은 한 장세(2025 상승장) — 기술 단계보다 약한 증거다.
- **쓰임(권한 사다리 §11 그대로)**: ① 검색식 후보의 관측 태그(가중 0) — tag edge 가 다른 태그와 같은 방식으로 잰다 ② 종목분석
  심층의 재무 거르개 표시 ③ 등급 축(§3-3)·사이징 가중은 ①의 측정이 승격 기준을 넘고 Shadow 재측정 뒤. 별도 진입 경로·별도 패키지가
  아니다(§7-2). 미장은 생존 편향 표본이라 이 규칙을 그대로 쓰지 않는다(관측 태그만, 측정 대기).
- 구현 = PLAN STR-30.

### 3-2b. 전략 카탈로그 (플레이북 11행 → 스윙 7행 유지, 단타 4행 폐기)

| ID | 플레이북 | 아키타입 | stop_source | 관리 (2026-10-06 전 행 = §7 구조 손절선 사다리, 아래 값은 폐지된 구 TP/트레일) | 판정 |
|---|---|---|---|---|---|
| S04 | SWING_BREAKOUT | BREAKOUT(16 디텍터) | resistance → base_low | 1.0R·25% / 3.0R·33% / 2.0R(chandelier 3.0) | **유지** — 우측꼬리 보존이 수익원, 조기익절 EV 함정 |
| S04R | SWING_RETEST | RETEST(돌파 후 리테스트 — B1 피벗·B2 저항→지지 전환, T4) | 셋업 X(B1 돌파 전 20봉 저점 · B2 전환 존 하단) | §7 구조 손절선 사다리 | **추가**(정민님 2026-10-11, STR-31 — 패키지 `S04_SWING_RETEST@1.0.0`) |
| S03s | SWING_PULLBACK_BUY | PULLBACK(close>MA200 하드) | support_zone_lo | 1.0R·60% / 1.5R / 1.0R | **유지** — 고승률·저RR, 6봉 후 손실 전환 prior |
| S06 | SWING_TREND_FOLLOW | PULLBACK(대금 급증) | support | 1.0R·25% / 2.5R·40% / 1.5R | **유지** — 러너 보존(Wilcox) |
| S09 | VALUE_PULLBACK_BUY | PULLBACK(CRR: 투매소진∧볼륨 리클레임∧질 필터) | support_zone_lo | 1.0R·60% / 1.5R / 1.0R + time-stop 4봉 | **유지** — 하락장 조건부 저점매수 |
| S10 | WYCKOFF_SPRING | PULLBACK(거짓이탈 리클레임) | support_zone_lo | 1.0R·60% / 1.5R·50% / 1.0R + time-stop 4봉 | **유지** |
| S07 | EVENT_GAP_FILL | PULLBACK(갭다운 리클레임 지속) | support(`premarket_low` 미생산) | 1.0R·50% / 2.0R / 1.0R | 유지, 표본 0 → 과설계 금지 |
| S08 | EVENT_CONTINUATION | BREAKOUT(형상∧뉴스급증∧신선∧레벨∧비공시차단, 랭커 부여) | resistance | 무주입(유형별 cohort 후) | 유지 |
| S01 / S02 / S03d / S05 | INTRADAY_ORB / VWAP_RECLAIM / PULLBACK_RETEST / MOMENTUM_CHASE | 장중 | orb_low / vwap / support_zone_lo / prior_high | eod_flatten | **폐기**(단타) — 실측 6주 발화 편중: SWING_BREAKOUT 75%+, INTRADAY_ORB 48회는 진입 어휘에서 지운다(구 DAY 표본은 사라지지 않고 성과 판독에서 UNKNOWN 코호트로 남는다 — `shadow_perf_reader` DAY 행은 "구 표본" 라벨). [코드 **삭제 완료** 2026-09-15 STR-3: 카탈로그·StrategySpec 4행 · 검색식 2종(DAY_SCALP_VOLATILITY·CLOSE_BET_WHIPLASH) · 후보 유형 3종(INTRADAY_ORB/VWAP/MOMENTUM) · 템플릿 6가족 · `eod_flatten`·DAY 슬리브 지평·승격 어휘 전부. 분봉 태그는 진입권한 없는 관측 태그로 잔존] |

**셋업 패키지 (STR-31, 정민님 2026-10-11 — 계약 `plan/impl/STR-31-setups.md` v1.2)**: 셋업 카탈로그 22종 + D3 의 33쌍(셋업 × 진입 타이밍,
`docs/research/2026-10-04-scan-setups/README.md` §2·§3)이 위 플레이북마다 패키지 하나로 발굴된다. 발견 = 러너 사실 `STRUCTURE.SETUPS` 의
후보 모양 쌍(READY ∧ 진입선 0.5 ATR 안 ∧ 관측 전용 아님 — C5 포함) · 시나리오 = 셋업 자신의 E·X(§4-1 아래 문단) · 진입 = 타이밍별 커널(§5,
계약 §4) · 관리·청산·자본 = S04 1.4.0 과 같은 정책·값(§7 구조 손절선 사다리 · §4-1 사다리 대역 · 1R = 계획 평단 − H). 새 셋업 패키지는 Shadow 와
모의(대회 계좌)에서 **바로 매매**한다(정민님 10-11 — 아래 '표본 ≥ 30 격리 승급'의 예외, live 는 이 결정 밖). 자본은 같은 틱 안에서 측정 기대값
순(수축 추정, 측정 전 = 아래 사전 순서) + 쌍별 동시 보유 상한 2 — `strategies/capital/setup_priority.v1.json`(배포 때 핀).

| 플레이북 | 패키지 | 셋업 쌍(타이밍) | 대기 라벨 | 트리거 TF | 추격 상한 |
|---|---|---|---|---|---|
| S04 | `S04_SWING_BREAKOUT@1.5.1` | A1 · A2 · A3(컵핸들·VCP·쌍바닥·플랫) · A5 · A6 · A7 · A9 (T2), A5 · A8 (T3) | BREAKOUT_WAIT | M15 | 3.0% |
| S04R | `S04_SWING_RETEST@1.0.0` | B1 · B2 (T4) | RETEST_WAIT | M15 | — (E 지정가) |
| S03s | `S03S_SWING_PULLBACK_BUY@1.0.0` | C2(EMA10·EMA21) · C3 · C4 · D1 · D2 (T4), C5 (T5) | SUPPORT_WAIT | M15 | 1.0% |
| S06 | `S06_SWING_TREND_FOLLOW@1.0.0` | C6 (T4), C1 (T5) | SUPPORT_WAIT | M15 | 1.0% |
| S09 | `S09_VALUE_PULLBACK_BUY@1.0.0` | E3 (T3·T6), E4 (T6), D3 (T4) | REVERSAL_CONFIRM_WAIT | M15 | 1.0% |
| S10 | `S10_WYCKOFF_SPRING@1.0.1` | E1 (T3) | REVERSAL_CONFIRM_WAIT | M15 | 1.5% |
| S07 | `S07_EVENT_GAP_FILL@1.1.0`(1.0.0 = V4 관리, 1.1.0 = 플레이북 PM-BRK, 2026-10-13) | F3 (T6) | REVERSAL_CONFIRM_WAIT | M15 | 1.5% |
| S08 | `S08_EVENT_CONTINUATION@1.1.0`(1.0.0 = V4 관리, 1.1.0 = 플레이북 PM-BRK, 2026-10-13) | F1 (T1), F2 (T4) | BREAKOUT_WAIT | M1 | 3.0% |

- **결정 c(정민님 2026-10-12, 계약 v1.14):** 러너 발굴 33쌍 → 31쌍. S1 선정층 감사(`docs/research/2026-10-12-selection-audit/`
  `RESULTS.md`·`DECISION-C.md`)에서 같은 날 같은 변동성의 무작위보다 확실히 못 고르고 VAL·민감도에서도 같은 방향인 A4(T2)·E2(T3)를
  발굴에서 뺀다 — S04 1.5.1 · S10 1.0.1 은 이전 판과 발견 규칙(V2)만 다르다. D1(T4)도 ADVERSE 지만 VAL 이 반대 방향이라 남기고
  Shadow 전방으로 확인한다. 같은 틱 안의 자본 순서 = **플레이북 카드 등급 → 점수 → 진입 키(먼저 트리거된 것)**(정민님
  2026-10-13 "현금이 모자라면 등급 순, 같은 등급 안에서는 점수 순", 리드 46 L5 — 셋업 우선 계층·표 순위는 순서에서 뺐다). 표의
  순위·측정 기대값(수축 순 R)은 자본 링크에 기록만 하고, 이 순서는 같은 틱에 겹친 주문 사이에서 작동한다(틱이 다르면 아래 '미리
  정한 자본 순위'; 쌍별 동시 보유 상한은 기록만, 정민님 2026-10-13 03:0x). 스캔·데스크는 33쌍을 그대로 보여 준다(A4·E2 는 '거래하는 패키지 없음').
- **미리 정한 자본 순위(정민님 2026-10-21 "몇분에 걸쳐 흩어져 신호가 들어와도 … 미리 순위를 정해둬야지")**: 틱이 달라도 먼저 트리거된 것이 현금을 가져가지 않는다. 계좌의 준비 후보(등급 바닥에 걸린 것 · 보유/매수 중 종목 제외) 전체를 같은 틱의 순서(카드 등급 → 섹터 안 종합: 카드 점수 50 · 섹터 대비 3개월 RS 30 · ADV 20, 섹터 안 백분위 → 점수 → 후보 id)로 미리 세우고, 아래 순위의 트리거는 진입선 가까이(현재가와 E 의 차 ≤ 1 ATR, 패키지가 `t4_hold_zone_atr` 를 선언하면 그 값)에서 기다리는 위 후보들의 **계획 금액 전체**(계획기 사이징 그대로 1차 요청 + 그 아래 계획된 본진입·다리 — 정민님 2026-10-22 "진입할 때 추가매수 물량까지 계산"으로 '2·3차 몫은 미리 빼지 않는다'를 뒤집음)를 떼고 남은 현금만 쓴다 — 모자라면 `CAPITAL_DENY` + `COMPETING_OPPORTUNITY`(`GATE_RANK_RESERVED{rank,above,reserved}`)로 놓아주어 현금이 풀리면 다시 발화한다. 위 후보가 멀어지거나 끝나거나 진입하면 그 몫은 풀리고, 섹터 5종목 상한에 걸릴 위 후보·보유/매수 중 종목의 후보는 잡지 않는다. 섹터 역할(×1.0/×0.5)은 그대로 [코드 `rust/stock-host/src/composition/plan/rank.rs` · `rust/stock-host/src/composition/runner/rank.rs`].
- **계획 금액 전체 예약(정민님 2026-10-22 "진입할 때 추가매수 물량까지 계산")**: 새 진입은 1차와 그 아래 계획된 본진입·다리 전체가 가용 현금에 들어갈 때만 선다 — 아니면 `CAPITAL_DENY`(`GATE_PLAN_UNFUNDED{plan,cash}`). 가용 현금 = 증권사 주문가능 현금(장부와 작은 쪽) − 열린 로트들의 아직 안 나간 계획 금액(예약) − 같은 틱 앞선 진입의 계획 전체 − 순위가 더 높은 대기 후보의 계획 전체. 열린 로트의 예약은 로트의 계획(영속 상태)에서 매 틱 도출되므로 재기동 뒤 같다; 계좌별(국장·미장 섞지 않음)이고 음수가 되지 않는다 — 현금이 예약을 못 받치면 새로 연 로트부터 받치고 나머지(규칙 이전에 연 로트)는 `LOT_PLAN_UNFUNDED`: 예약 없음·그 다리는 내지 않음·팔아서 메우지 않음. 예약은 다리가 나가면 그 주문의 현금이 되고, 손절선이 다리 가격 이상으로 오르면(`LADDER_UNDER_STOP`)·시나리오 무효/종료·본진입이나 불타기가 계획을 거두면·사다리 프로필 다리 수명이 지나면 바로 풀린다(같은 판단 안에서 그 로트의 불타기에 먼저 쓰일 수 있음). 불타기는 계획에 넣지 않고 남은 현금으로만 판단. 보호 청산은 현금을 읽지 않는다 [코드 `rust/stock-host/src/composition/manage.rs` `plan_funding` · `runner.rs` `plan_reserve` · `plan.rs` `rank_check`].
- S04 1.4.0(`D1_BREAKOUT` 검출기 2종)은 파일·지문 그대로 남고, 1.5.0 활성화 때 NO_NEW 다(리드 결정 10-11, 계약 v1.5 — 열린 1.4.0 lot 은
  1.4.0 관리 그대로). 트리거 TF 는 T1 이 있는 S08 만 M1, 나머지는 M15 — ① 선제손절이 1.4.0 그대로(M15 종가 3개, S08 = M1 × 45 = 같은
  45분). S08 의 준비 이후 판정은 M15 롤업 + 당일 M1(M1 lane 은 당일만).
- 사전 순서(측정 전 prior, 증거 아님): 돌파 A1…A9 → 리테스트 B1·B2 → 눌림 C1…C6 → 지지 D1·D2·D3 → 반전 E1·E2·E3(T3·T6)·E4 → 이벤트 F1·F2·F3.
  측정 = 사전등록 E1(`docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md`, 일봉 L2 하네스) — 사다리 의존 쌍(S04 1.5.0 T2 의 스타터 ·
  C4 · D2 · D3)은 하네스 v2(사다리 leg) 전까지 순위에 쓰지 않는다.
- **D3 하락추세 지지선 분할 매수**(S09): SMA50 < SMA200 ∧ 종가 < SMA200 · 상태 Active ∧ touches ≥ 2 인 가장 가까운 지지존, 종가 ∈ [존 하단, 존 상단 +
  0.5 ATR] · E = 존 상단, X = 존 하단 · 균등 3분할 E · ⌊(E + X)/2⌋ · ⌊X + (E − X)/4⌋(C4·D2 도 같은 사다리), Σqᵢ(pᵢ − H) ≤ 1R. 이 균등 3분할은 사다리 프로필이 없는 시장·판의 기하(`SETUP_LADDER_PAIRS`)다 — V6 판의 KR·US 는 프로필 쌍(§4-1 '사다리 프로필': 다리 가격은 지지 밴드 상단, 금액 2:1:1, 계획 손실 L = T-III 100 bp × 등급 × 역할)이 다스린다 [코드 `strategies/packages/S09_VALUE_PULLBACK_BUY/1.6.0/strategy.toml:219-221`]. **충동적 물타기 금지(§0·
  §5-2)와 다른 점**: 세 가격·수량·총위험(1R)이 첫 체결 전 발견 때 고정되고, 내려가며 더하는 주문이 없으며, X 확인 이탈이면 미체결 leg 를 거두고
  EXIT_BY_AVG 로 나온다. §7-1b 불타기는 손절선 ≥ 평단일 때만이라 손실 쪽 추가가 아니다.

- **2026-10-18 — 새 쌍 5 · 발견 규칙 3**(정민님 10-18 #2, FLOW §1-2): C7 피보나치 0.618 되돌림 · C8 FVG 메움 · D4 추세선 지지(T4) · E5 상승 초입 구조 돌파(T2) · F4 악재 소화 반등(T3 — 품질 = 1차 필터 통과 ∧ 현금 품질, `stock_analysis::scan_setups::f4_quality`) [코드 `stock_data::screen::setups` scan-setups.2026-10-18.8 · 발견 규칙 `D1_SETUPS_STRUCTURE_PULLBACK_V1`·`D1_SETUPS_EARLY_UPTREND_V1`·`D1_SETUPS_ADVERSE_ABSORB_V1`]. 이 쌍을 거래하는 패키지 = **V6 회차(2026-10-19, T1.9)** `S12_STRUCTURE_PULLBACK@1.0.0`(C7·C8·D4 T4, `SWING_PM_V6` 사다리 프로필, `[entry] t4_hold = "ON"`) · `S13_EARLY_UPTREND@1.0.0`(E5 T2, `SWING_PM_V4`) · `S14_ADVERSE_ABSORB@1.0.0`(F4 T3, `SWING_PM_V4`) — 셋 다 `risk_budget_policy_ref = "SETUP_TYPE_RISK_TIERS_V1"` [코드 `strategies/packages/S12_STRUCTURE_PULLBACK/1.0.0/strategy.toml:154`·`:163` · `S13_EARLY_UPTREND/1.0.0/strategy.toml:169`·`:178` · `S14_ADVERSE_ABSORB/1.0.0/strategy.toml:138`·`:147`].

전략 추가 3스텝(카탈로그 1행·StrategySpec 1행·firewall 핀 same-commit) [코드]. 새 엔진은 격리 운영으로 표본 ≥ 30 후 승급(Mark Douglas 메커닉 원칙, aibrain).

### 3-3. 후보 등급 A/B/C/D — 셋업이 중요하게 보는 지표 + 종목 자체 등급 (정민님 O4 2026-10-25)

정민님 2026-10-25: "등급은 그 셋업이 중요하게 보는 지표 + 종목 자체 등급". 카드 하나(`stock_strategy::playbook::score`)가 셋업의 핵심 지표 점수 `P` 와 종목 자체 점수 `S` 를 섞어 결합 점수 `C = w·S + (1 − w)·P` 를 내고(`S` 가 효력 = 그 커버리지 ≥ 0.5 이고 점수가 있을 때, 아니면 `C = P`), `C` 하나가 등급·위험 칸·진입 문턱·자본 순서를 정한다. 아래 표는 FIX-1025 C6(d) 새 버전 패키지가 핀한 `PLAYBOOK_SCORE_V2`(규칙 `playbook_score.2026-10-25.10`, 스토리 `STORY_RULE_V2`)다. **2026-10-26 V3 판 패키지(S03S · S06 · S09 1.6.0, S04 1.10.0, S04R · S10 1.5.0, S11 · S12 1.3.0, S13 · S14 1.2.0)는 `PLAYBOOK_SCORE_V3` 를 핀한다 — V2 와 다른 칸은 표 아래 'V3' 에.**

| 셋업(플레이북) · 패키지 | 핵심 지표 `P` — 지표끼리 등가중 [U], 한 지표의 여러 행은 그 몫을 똑같이 나눔 | 스토리 가중 `w` [U] |
|---|---|---|
| **PB-BRK** 베이스 돌파(VCP 포함) · S04 1.9.0 · S13 1.1.0(E5) | 7 지표 × 1/7: 거래량(시간대 RVOL — 1.5–5 배가 만점, 10 배에서 0.3, 과열 감점) · 베이스 질(수축 횟수 · 마지막 수축 폭 · 거래량 마름) · 상대강도(3 개월 시장 대비 · 52 주 고점 근접) · 피벗 거리(3 % → 0) · 섹터 강도(섹터 RS) · 추세 질(TF 정렬 · 주봉 HH/HL) · 저항 여유(다음 저항까지 R 1 → 3) | 0.35 |
| **PB-BRK-PB** 돌파 뒤 눌림 · **PB-RET** 되시험(같은 표) · S04 돌파 확정 뒤 · S04R 1.4.0 | 6 지표 × 1/6: 눌림 깊이(ATR 2.5 → 0.5 · 돌파 저점 지킴) · 돌파 거래량(1.4 → 2.0 배) · 상대강도(시장 · 섹터 대비) · 섹터 강도 · 눌림 거래량 마름(1.0 → 0.4) · 되찾기 강도(M5, ATR) | 0.35 |
| **PB-PULL** 지지 눌림(사다리) · S03S · S06 · S09 1.5.0 · S12 1.2.0 | 6 지표 × 1/6: 지지대 세기(근거 수 · TF 수 · E 지지 유지) · 추세 질(D1 HH/HL · TF 정렬(눌림 자리가 정점) · 주봉 HH/HL · SMA50 기울기) · 눌림 거래량 마름 · 상대강도(3 개월 시장 대비 · 52 주 고점 근접) · 무소식 창(스토리가 효력이면 `S` 의 악재 없음으로 세고 `P` 에서 빠짐 — 한 신호 한 곳) · 저항 여유 | 0.30 |
| **PB-REV** 반전 · S10 1.4.0(E1) · S14 1.1.0(F4) | 4 지표 × 1/4: 투매 거래량(1.5 → 4 배) · 되찾기 강도(M5) · 지지대 세기(근거 수 · TF 수) · 무소식 창 | 0.45 |
| **PB-MOM** 장중 모멘텀 · S11 1.2.0 | 5 지표 × 1/5: 촉매(오늘) · 시간대 RVOL · VWAP 위치(σ) · 섹터 주도 순위 · 섹터 열기(오늘 섹터 수익 · 급등 수) | 0.35 |
| **PB-EVT** 이벤트 · S07 1.3.0 · S08 1.3.0 | 표 = 3 지표 × 1/3: 촉매 신선도(오늘) · 이벤트 날 거래량(시간대 RVOL) · 갭 유지(VWAP 위치) — 뉴스 건수 급증 하나로는 아무것도 정하지 않는다(정민님 10-18 ②, 생산자도 없음). **단 S07 · S08 은 공장 V1(`SETUP_SCENARIO_FACTORY_V1`)이라 점수 표를 핀할 수 없고(컴파일러 `PolicyIncompatible`) 카드가 없다 — 등급 관문 밖, 기본 위험(B 칸)으로 진입** | 0.50 |

| 공통 칸 | 값 | 코드 |
|---|---|---|
| 종목 자체 점수 `S`(모든 셋업 같음) | 4 축 × 1/4: 이익 성장 · 품질(각 1/8) · 실적 서프라이즈 · 스마트머니(상승/하락 거래량 · 큰손 순매수, 각 1/8) · 촉매 · 악재 없음(각 1/8) | `story.rs` `StoryContext::Stock`, `stock_story` |
| 모르는 행 | 0 도 정상도 아님 — 분모에서 빠지고 커버리지(`coverage_ppm`)로 드러남. 커버리지 0.5 미만은 `coverage_low` 기록(등급을 바꾸지 않음), 아는 행이 하나도 없으면 점수 없음 → `SCORE_COVERAGE_LOW` 로 진입 거부 | `ScoreCard::scored` |
| 등급 컷 | `C` 기준 A ≥ 0.75 · B ≥ 0.55 · C ≥ 0.35 · D 그 밖 [U] | `score.rs` |
| 진입 | **A · B 만**(설정 `[runner] entry_grades`, 기본 A,B). C · D 카드는 관문 `g19c4` `GATE_GRADE_NOT_ADMITTED`, 공장 V2 패키지의 카드 없는 초안(표 없는 플레이북)은 `g19c5` `GATE_GRADE_UNGRADED` — 관찰 목록에는 남는다. 같은 집합을 주차 · 순위 보류(C3)와 시작 매수(`size_starter`)도 읽는다 | `strategies/judge/gate.toml`, `plan.rs` `ungraded` |
| 크기 | 위험 예산 × 등급 한 칸: A 1.25 · B 1.00(C 0.75 · D 0.50 은 진입하지 않으니 기록만) — 크기에 닿는 길은 이 칸 하나(다른 곱수 없음) | `ScoreCard::apply_tier`, `TIER_A_PPM` |
| 관리 프로필의 종목 등급 S/A/B/C | 별도 표(`GRADE`: 이익 성장 · 서프라이즈 · 촉매 · 테마 · 수급 · 뉴스)에 같은 컷(S ≥ 0.75 · A ≥ 0.55 · B ≥ 0.35) — 단타/스윙 프로필과 V2 핀의 B 등급 사다리(H4(a))가 읽는다 | `playbook::profile::STOCK_GRADE_CUTS_PPM` |
| 가중 재교정 | 모든 가중 · 앵커 · `w` 는 [U] 사전등록 — A · B 기록이 플레이북마다 n ≥ 100 쌓이면 Shadow 전진 성과로 다시 정한다(바꾸면 새 규칙 · 새 패키지 버전) | §11 |

**V3 (2026-10-26, 규칙 `playbook_score.2026-10-26.11` · 스토리 `story.2026-10-26.5`).** 정민님 10-26 "모르는건 중립이 맞고 왜 모르는지 파악해보자 — 수집이 불가능하면 빼고 오류면 고친다" + S2 측정(`docs/research/2026-10-26-setup-stories/RESULTS.md`, KR DEV, 같은 날 · 같은 변동성 무작위 대비):

| 칸 | V2 | V3 | 근거 |
|---|---|---|---|
| 모르는 행 | 분모에서 빠짐(아는 행만으로 점수) | **0.5 중립으로 가중에 남음**(`UnknownRule::Neutral`, 카드에는 상태 · 원인 그대로, `f` 는 비움). 커버리지는 아는 무게 그대로 보여 준다. 아는 행이 하나도 없으면 여전히 점수 없음 | 모르는 칸이 많을수록 남은 몇 칸이 등급을 혼자 정하던 문제(아는 칸 하나가 1.0 이면 P = 1.0) |
| 종목 자체 `S` | 4 축(이익 · 서프라이즈 · 스마트머니(UD + 순매수) · 촉매/악재) | KR 3 축 = 이익 성장 · 품질 1/3 · 상승/하락 거래량 1/3 · 촉매 · 악재 없음 1/3. US 4 축 = 이익 · 품질 1/4 · 서프라이즈 1/4 · 상승/하락 거래량 1/4 · 촉매 · 악재 1/4. 효력 = 점수가 있으면(모름은 이미 0.5) | 큰손 20일 순매수(SM20) 상위 3분위 −0.013 (t −3.4) · 가격 정체 중 매수 −0.024 (t −3.8) 역방향 → 정(+) 가중 제거. US 13F 변화는 수집 안 됨. KR 추정치 이력 없음 → KR 서프라이즈 수집 불가 |
| PB-PULL · PB-BRK-PB/PB-RET 상대강도 칸 | 3 개월 RS(시장 · 섹터) · 52 주 고점 근접 | **200일선 이격 범위**(`sma200_extension_pct` = (종가 / SMA200 − 1) × 100: −10 % 0 → 0–15 % 1 → 35 % 0) | 상승 추세 안 '덜 뜬' 눌림만 확실히 고름: C3 SMA50 첫 닿음 × UP_COOL +0.139 (t 6.3) · C2 EMA21 × UP_COOL +0.112 (t 5.3). 이평 눌림 이격 0–5 % +0.101 · 5–10 % +0.111 · 10–14 % +0.087 · 20–30 % +0.027 · 30 % 초과 −0.029. 눌림에서 RS 증분 −0.02 ~ −0.036 (t ≈ −4) |
| PB-BRK 상대강도 칸 | 3 개월 RS · 52 주 고점 근접 | 52 주 고점 근접만 | A2 박스 돌파 × 고점 근접(NEAR) B20 +0.055 (t 3.6). 리더(RS 상위) 상태 −0.039 |
| PB-REV · PB-MOM · PB-EVT | — | V2 표 그대로(모름 = 0.5 만 다름) | |

**④ AI 최종 선정(정민님 2026-11-01, `plan/impl/DESK-1101-RUN.md` I-3·I-4)**: 위 카드 등급(A/B)과 종목 등급(S/A) 관문을 지난 후보를 Claude 가 장전에 검수한다 — 시장 판독 → 후보마다 국면 적합·추세·타이밍·수급·상대강도·재료·밸류·손익비·반대 논거 → `FINAL`(그날 매매) · `WATCH`(관심, 신규 진입 없음) · `REJECT`(제외) → PM 패스(겹침 강등·순위). 러너는 `WATCH`·`REJECT` 를 `GATE_AI_NOT_FINAL` 로 거부하고, 검수가 없으면 규칙대로 진입한다(`AI_FALLBACK_RULE`). AI 의 시나리오 조정은 레벨 메뉴 id 로만, 1단계에서는 저장·표시만 한다. [코드 `stock-strategy/src/playbook/ai_selection.rs` · `stock-host/src/report/select/` · 러너 관문 `composition/plan.rs` `ai_selection_refusal`]

S2 가 함께 보인 것 — 다음 판의 재료(아직 표에 넣지 않음): 시장 낙폭 KDD ≤ −10 % 구간에서 눌림이 더 강함(C3 +0.188 · EMA21 +0.178, 기술 통계) · '좋은 종목 싸게'(CHEAP_Q 상태) B20 +0.058 (t 3.5) · 수축 위 돌파(TIGHT)와 A6 돈치안 20 은 KR 20 세션 기준 역방향 · 섹터 강세 · 매물대(VPVR) · FVG · 피보나치 · 갭 메움 · 근거 겹침은 2단계 패널(KR · US)에서 잰다. 절대 승률이 아니라 무작위 대비 우위이고, 진짜 표본 밖은 Shadow 다.

이전 버전 패키지(점수 핀 없음 — 보유 lot 과 그 판으로 연 후보)는 동결된 `PLAYBOOK_SCORE_V1`(규칙 `playbook_score.2026-10-18.9`: 플레이북 × 레짐 5 × (1 + 4) 문헌 사전 가중표, `S` = 플레이북 계열 스토리)로 그대로 채점된다 — 지문이 저장값과 같다(`fingerprint.rs` 가 패키지가 핀한 표에서 규칙 토큰을 읽음, 시험 `golden_package_fingerprints`). 레거시 Python(`stockbot/`) 경로의 `candidate_grade` · conviction 6 축 · 등급 배수 체인은 Rust 러너가 읽지 않는다 — 그 기록은 이 절의 2026-10-25 이전 판(git 이력).

[V3 코드 `score.rs` `ScoreTables::V3` · `table_v3` · `BRK_V3` · `BRK_PB_V3` · `PULL_V3` · `weigh_with` · `UnknownRule` · `NEUTRAL_F_PPM`, `story.rs` `STOCK_KR_V3` · `STOCK_US_V3` · `stock_story_v3`, `stock-features` `score_geometry::sma200_extension`, `registry/policy.rs` `PLAYBOOK_SCORE_V3`, 시험 `golden_playbook_score` `a_v3_card_counts_the_unknown_rows_neutral` · `golden_story` `the_v3_stock_story_drops_the_net_buying_and_counts_unknown_neutral` · `golden_setup_packages` `the_v3_round_moves_only_the_score_pin`]

[코드 `rust/stock-strategy/src/playbook/score.rs` `ScoreTables::V2` · `BRK_V2` · `BRK_PB_V2` · `PULL_V2` · `REV_V2` · `MOM_V2` · `EVT_V2` · `TableV2::w_story_ppm` · `score_combined` · `MOVED_ROWS`, `story.rs` `STOCK`, `registry/policy.rs` `PLAYBOOK_SCORE_V2` · 패키지 `[scenario] score_policy_ref`, 시험 `golden_setup_packages` `the_fix_1025_versions_pin_the_v2_ladder_and_its_stop`]

### 3-4. 레짐 — 필터가 아니라 스케일러

이진 레짐 필터는 임계 과적합과 √n 표본 손실(거래 40% 로 걸러내면 t 2.50→1.58)을 낳는다(aibrain stocks/README) → 레짐은 **사이징 곱수**로만: BREAKOUT bear 0.6·sideways 0.8·bull 1.0, 그 외 archetype bear 0.8·sideways 0.9 [코드, prior]. 하한 0.5, 0 금지. 라벨러 = SMA200 5-factor vote + ADX14 ≥ 20 [코드]. 시장 방향 하드 게이트(50일선 위 ∧ 50>200)는 **ACCUMULATE 신규 편입에만** 적용(오닐 "4종목 중 3은 시장 방향") [S].

### 3-5. 시장 문장 문법 · Family · TF 역할 [목표 — Brain `02_SCANNER_STRATEGY` LOCK v0.1]

시장 사실과 Brain 행동 상태를 분리한다. 기본 표현 = `ENTITY + HORIZON + PRIMARY_TF + STRUCTURE + RELATIONSHIP[] + TRANSITION_SEQUENCE[] + CONTEXT[] + EVIDENCE[] + MARKET_CONDITION[]`.

- Structure = 차트 큰 모양(피벗/스윙 → 폴리라인 → 지지·저항 존 + 강도·터치·거부·역할전환 메타 → 추세/채널 기하). 지지·저항은 한 줄 가격이 아니라 **존**.
- Relationship = 대상(지지·저항·HTF 레벨)과의 위치 관계. 상위 TF 레벨은 하드 게이트가 아니라 상태: `APPROACHING_HTF_RESISTANCE / BREAKING / HTF_BREAK_CONFIRMED / HTF_RETESTING / HTF_RETEST_HELD / HTF_REJECTED / OPEN_SPACE_ABOVE`.
- Transition = `APPROACH / TOUCH / TEST / BREAK / ACCEPT / RETEST / HOLD / REJECT / RECLAIM / FAIL / INVALIDATE / CONTINUE` 행동 순서.
- Context = Family 안의 세부 스토리(압축·다이버전스·매집/분산·소진·갭·변동성 확장·섹터/이벤트), 복수 부착. Evidence = RSI/MACD/RVOL/수급/RS 원본값 보존. Market Condition = HALT·bad data·유동성 실패·상하한 lock 등 거래 환경(Family 아님).
- TF 역할: 각 플레이북은 `PRIMARY_TF / CONTEXT_TF / TRIGGER_TF` 를 가진다(예: 스윙 = 60분 Primary · 1D/1W Context · 15/30분 Trigger — 4시간봉은 정답지 v2 에서 폐기). 상위 TF 구조는 해당 종가·주요 이벤트 때만, 하위 TF 는 봉 마감마다 재계산하고 구조가 안 바뀌면 거리·관계만 DELTA 갱신.
- 원칙: 새 패턴·맥락·근거가 생겨도 새 전략·Family 를 자동 생성하지 않는다. **Family 는 적고 안정적으로, Context 는 풍부하게, Evidence 는 원본 그대로.**

**8 Core Family** = `F01 TREND_CONTINUATION · F02 BREAKOUT_CONTINUATION · F03 BREAKOUT_FAILURE · F04 PULLBACK_CONTINUATION · F05 STRUCTURAL_BREAKDOWN · F06 REVERSAL · F07 RANGE_STATE · F08 RECLAIM_RECOVERY` + **`UNRESOLVED`**(= `TRANSITIONAL / MIXED / INSUFFICIENT_STRUCTURE / SHOCK_UNRESOLVED` — 애매한 시장을 억지로 8개에 넣지 않는다, 9번째 Family 아님). **Family 불변식**: ① 한 symbol × 구조 범위 × horizon 의 Primary Family 는 하나 ② 다른 TF 에서 다른 Family 는 정상 ③ BREAK 같은 사건 발생 ≠ 즉시 Family 변경 — ACCEPT/HOLD 등 새 상태가 성립해야 전환 ④ 새 Family 는 8개로 설명되지 않고 독립 행동·결과 특성이 Lab 에서 검증될 때만 승격. **경계**: F01 vs F02 = 기존 영역 지속 vs 새 Boundary 확보 · F02 vs F08 = 처음 얻는 영역 vs 잃었던 영역 회복 · F03 vs F05 = 새 영역 확보 실패 vs 원래 영역 상실 · F04 vs F08 = 구조 유지 조정 vs 상실 후 회복 · F06 = 단일 사건이 아니라 방향성 자체의 전환. (GPT handoff 2026-09-20 §3) Family 는 전략 개수가 아니다. 플레이북(§3-2b)은 Family 위의 교체 가능한 **플러그인**(Discovery 계약 + Scenario Factory + Entry 정책 + Invalidation + PM 정책 + Exit 정책)이며 Scanner Core 는 플러그인 의미론을 하드코딩하지 않는다.

| 플레이북 | Family 귀속 [prior — Lab 확정 전] |
|---|---|
| S04 SWING_BREAKOUT · S08 EVENT_CONTINUATION | BREAKOUT_CONTINUATION |
| S03s SWING_PULLBACK_BUY | PULLBACK_CONTINUATION |
| S06 SWING_TREND_FOLLOW | TREND_CONTINUATION |
| S09 VALUE_PULLBACK_BUY | REVERSAL |
| S10 WYCKOFF_SPRING · S07 EVENT_GAP_FILL | RECLAIM_RECOVERY |
| HIDDEN_GEM(§3-2) | Family 없음 — `discovery_axis = QUALITY`(`WATCH_REASON → WAITING_FOR → OPPORTUNITY_REASON → CANDIDATE`), 진입 시 현재 Primary Family ∈ `eligible_families` |

Discovery 3축 = `STRUCTURAL / QUALITY / ANOMALY`. Anomaly Radar(가격·거래량·RVOL·변동성·갭·이벤트 충격)는 진입 권한이 없고 원인 해소 후 기존 후보를 강화하거나 새 구조 후보를 만든다. 자동 전체시장·워치리스트·사용자 지정 종목은 별도 모드가 아니라 같은 Scanner Core 에 `Universe` 와 `Enabled Strategy Set` 만 다르게 넣는다.

**전략 패키지 계약(Strategy Package, 아스트라 2026-09-20 채택)** — 전략 = 매매 함수가 아니라 **스캔·시나리오·진입·자본·관리·청산·집행·검증·데이터 요구를 한 단위로 선언한 패키지**. 패키지를 꽂으면 필요한 데이터 구독·재계산 사건·상태 전이·검증 항목·화면 설명이 함께 연결된다. Family : Strategy = 1 : N.

| 구성 | 선언 내용 |
|---|---|
| 식별·버전 = **Semantic ABI v1** | `schema_version · strategy_id/strategy_version · grammar_version · feature_contract_version · scenario_factory_version · pm_policy_version · capital_policy_compatibility · execution_semantics_version · unknown_policy · numeric_semantics(틱/고정소수점/반올림) · time_semantics(occurred/available/ingested/decision) · **ordering_key**(primary = `engine_delivery_seq`/`canonical_event_seq` — 인과 순서; `event_time·available_at·ingested_at·decision_at` 은 메타데이터이지 정렬 키가 아니다(timestamp 사전식 정렬은 인과를 뒤집을 수 있음, GPT 4차 §7 정정) · 동일 seq tie-break = `priority_class → source_seq → stable_id`; 동일 Event Tape + 동일 ABI + 동일 seed = 동일 intent 순서) · **clocks 3종**(EVENT = 시장 사건 발생 · KNOWLEDGE = Brain 이 알 수 있게 된 시각 · ENGINE = 런타임 처리 순서) · **deadline**(`deadline_ms · deadline_class · miss_policy` — capability 별: Discovery = SKIP/DEFER · Candidate = STALE/ABSTAIN · Entry = ABSTAIN_ENTRY · **PM 보호 = ABSTAIN 금지, fallback protection** · Reconciliation = NEW_RISK_BLOCK + escalate)` + **`decision_semantic_fingerprint.v1`**(Strategy+Grammar+Feature+PM+Capital+Execution+Data revision + **`family_classifier_version` + `transition_commit_policy_version`** 을 독립 축으로 묶은 의미 지문 — 코드 해시가 아님, classifier 만 바꾸는 surgical ablation 가능). **계약 = schema-first 3층**(GPT 4차 §2): ① 기계 판독 **target contract schema**(`contracts/semantic_abi.v1`, 항목마다 상태 `PROPOSED / LOCKED_TARGET / IMPLEMENTED / VERIFIED / DEPRECATED`) ② runtime 구현(enum·dataclass, import-time 가드 — 현행 `StrategySpec` 가드 방식; **`IMPLEMENTED` 이상만 runtime enum 에 존재**, 미구현 목표는 schema 에만) ③ conformance report(schema ↔ runtime ↔ 문서 대조). 이 표와 `ARCHITECTURE.md` 표는 schema 에서 생성, 산문 grep 린터는 보조 |
| 데이터 계약 = **Capability Manifest** | provider 를 직접 import 하지 않고 능력으로 요구: `required[]`(예 `OHLCV.D1`, `STRUCTURE.ZONES`) · `optional[]`(예 `SECTOR_RS`, `EVENT_NEWS`) · `forbidden[]`(예 `BROKER_ORDER_WRITE`) + TF·준비 기간·허용 지연·**결손 시 행동**(`unknown_policy`: REQUIRED 결손 = 보류/등급 하향 중 무엇, optional 결손 = 선언된 행동 밖 금지) |
| 탐색 규칙 | 어떤 구조×사건 조합에서 후보를 만드나 |
| 시나리오 생성 | 진입·무효화·목표·유효기간·분할 좌표 |
| 진입 정책 | 즉시·확인 대기·리테스트 횟수·분할 주문의 상태 전이 |
| 자본 요청 | 손절폭 기반 수량(§5-3) 인지 목표비중 트랜치(§7-2) 인지 + planned tranches·invalidation·loss-at-invalidation·horizon·자본 점유·노출 — 승인·축소·보류는 **계좌 단위 Capital Brain**(§1 계좌 독립, "전략은 자기 Scenario 를 알고 Capital Brain 은 그 계좌의 모든 전략을 안다"). Scenario 를 risk budget 에 맞춰 왜곡하지 않는다 |
| 포지션 정책 | 유지·추가·축소·트레일·정책 전환 조건, 증액·축소 동시 성립 시 우선순위 |
| 청산 정책 | 논지 무효화·구조 이탈·시간·목표 도달의 우선순위 |
| 집행 요구 | 주문 유형·가격 제한·취소 조건·부분 체결 처리 |
| 검증 계약 | 비교 기준·검증할 가설·실패 사례·허용 백테스트 정밀도 |

- **정의 ≠ 인스턴스**: 패키지는 규칙, 인스턴스는 특정 후보·포지션의 상태(같은 버전이라도 종목마다 좌표·상태가 다르다).
- **패키지 3층 + Runtime Profile**(GPT 5-package challenge·답신 5·대표님 결정 handoff 2026-09-20): ① **Authoring Weapon Spec**(사람이 쓰는 작은 원본 — 거래 논리 + typed policy 참조만: Discovery/Scenario/Entry/Management/Exit/CapitalRequest 정책 라이브러리) → 컴파일러(`Parse → Schema Validate → Resolve Policy Refs → Capability Check → Type Check → Semantic Invariants → Expand Defaults → Normalize Units → Freeze Versions → Fingerprint`) → ② **Normalized Strategy IR**(완전 전개, `SAME_AS`·상속·숨은 기본값·미해결 참조 = 0) → lower → ③ **Executable Package**(Rust `stock-core` 단일 — 현행 Python 은 S8 G 섀도우 패리티의 기준선으로만 쓰고 신규 Python 구현은 없다). **산출물 매핑(IN-0011 · 대표님 승인 2026-09-20 §5)**: source = `strategies/packages/<STRATEGY_ID>/<VERSION>/strategy.toml`(= ① Authoring, 선언 항목 identity/version·data_contract·discovery·scenario·entry·capital_request·position_policy·exit_policy·execution_requirements·validation_contract) → Rust compiler(`schema/type 검증 → dependency/TF/missing-policy 검증 → state transition compile`) → **정규화 IR 산출물**(= ②, 완전 전개본 — `spkg.json` 감사 투영과 별개로 존재해야 한다) → `strategy.spkg.pb`(= ③ Protobuf canonical runtime artifact) + `strategy.spkg.json`(사람 감사용 투영) + `manifest.json`(`package_id · strategy_id · version · compiler_version · source_hash · config_hash · feature_revision · engine_compatibility · created_at`). hash = normalized source + dependency versions + compiler version 의 SHA-256. 포지션 개시 시 `strategy_package_id/hash/version · scenario_id/revision · position_policy_version · entry_decision_id` 를 고정하고, 새 package 배포 뒤에도 기존 포지션은 entry 시점 package 에 pinned — explicit migration event 없이 mutation 금지. **Runtime Profile** = clock/ordering · numeric · execution FSM · reconciliation · safety(kill) · capability enforcement · fill truth · revision 기계 — **Strategy 의 층이 아니라 IR 옆에 결합되는 실행환경 계약**이며 Weapon 이 override 할 수 없다(ABI 표의 해당 필드는 profile 참조). Weapon 소유 = `Discovery → Scenario → Entry(guard 만: can_arm/can_trigger/invalidate) → Capital Policy → PM → Exit` — Weapon 이 소유하는 것은 **Capital Policy(선언: 방식·리스크 예산·트랜치·손실 정의 참조)**이고, 구체 **Capital Request(인스턴스: 진입가·무효화 기하·수량·계좌 상태로 계산한 손실액, scenario revision 귀속)**는 runtime 이 Scenario 마다 생성한다(IN-0012 P0-3, 코드 = `stock-domain` `CapitalPolicy`/`CapitalRequest`). **타입 분리**: `discovery_axis ∈ {STRUCTURAL, QUALITY, ANOMALY}`("무엇을 볼까")와 `family ∈ {F01~F08, UNRESOLVED}`("지금 가격이 뭘 하나")는 다른 필드 — **QUALITY 는 Family enum 에 없다.** **`eligible_families[]` = 모든 Weapon 이 선택적으로 선언할 수 있는 범용 계약**(대표님 채택 2026-09-20): Discovery hit ≠ Entry 허용 — Entry 직전 현재 Primary Family ∈ eligible 이어야 하고 불일치 = `WAIT/NO_ENTRY`, `UNRESOLVED` 는 Weapon 이 명시 허용하지 않는 한 Entry 금지. ACC v1 = QUALITY 축 + eligible `[F01, F04, F07, F08]`. **Scenario 무효화 ≠ price stop**: `price_stop: NONE` 일 수 있어도 무효화는 `≥1` 필수 — ACC 는 `thesis_invalidation · capital_plan_invalidation · data_validity(상장·데이터)` 세 축 REQUIRED. `CapitalRequest` = tagged union `RiskBased{loss_at_invalidation!, planned_tranches} | TargetWeight{target_weight, accumulation_plan}`(RiskBased 는 loss definition 없이 컴파일 불가, TargetWeight 에 R 필드 강제 금지, FixedNotional 은 필요 시). Scenario = 공통 envelope(identity·horizon·market sentence·entry_opportunities[]·invalidation[]·revision·policy_refs) + policy composition — Weapon 마다 Scenario class 증식 금지. 공통 Entry FSM(`WATCH→ARMED→TRIGGERED→ORDER_PENDING→ACTIVE`)은 Runtime 소유.
- **모듈 조립**: 같은 스캔에 진입 정책만, 같은 진입에 PM 만, 같은 전략에 자본 정책만 교체 가능. 단 실행·검증 시엔 **모듈 버전을 고정한 완성 패키지**로 취급 — PM 하나만 바꿔도 새 실험이며 기존 검증 결과를 승계하지 않는다.
- **전략 상태 3단**: `활성`(신규 허용·해당 버전 관리) / `신규 중단`(신규 금지·기존 포지션은 기존 버전으로 계속) / `종료`(잔여 포지션·주문 0 일 때만). **포지션은 진입 당시 전략·시나리오·PM 버전에 고정**되고, 새 PM 으로 옮기려면 명시적 정책 전환 이벤트로 남긴다 — 배포 때문에 지난달 포지션이 다른 전략으로 바뀌는 일이 없어야 한다.
- **동일 종목 다중 전략 = lot 당 관리자 1, 조언자 N**: 논리 노출은 전략별 attribution, 브로커 포지션은 계좌×종목 net, **lot/트랜치마다 `management_owner_strategy` 하나**(`originating_scenario_id/revision` 귀속, LIVE-7). 다른 전략은 `ADVISORY_INTENT` 만 내고, Central Position Coordinator 가 브로커 행동을 합성한다(예: W01 이 70주 HOLD·W07 이 자기 30주 EXIT → 브로커 SELL 30, attribution W07). 같은 lot 을 두 PM 이 동시에 수정하는 것은 구조적으로 불가능.
- **Candidate 상태 ≠ Entry 상태 ≠ 주문 상태**: Candidate = `DISCOVERED → OBSERVING → SCENARIO_READY → Entry 인계`. ARMED/TRIGGERED 는 Entry 소유, 주문 상태는 Execution 소유 — 한 필드에 섞지 않는다. **Candidate identity** = `instrument_id + strategy_id/version + structural_scope + horizon + discovery_epoch` — 같은 종목·전략의 새 돌파 사이클은 새 `candidate_id`, 만료된 Candidate 의 revive 금지.
- **Scenario = 불변 판단 스냅샷**: `scenario_id` = 논리적 기회, `scenario_revision` = 새 정보로 갱신된 판단. 각 revision 불변, 최신 포인터만 가변. rev1 에서 진입한 포지션은 `originating_scenario_revision=1` 영구 보존, rev3 PM 으로 바꾸려면 policy migration 이벤트(현재 시나리오를 과거 판단에 덮어쓰는 회고 오류 차단).
- **Family 히스테리시스**: BREAK 발생 → `PROVISIONAL: BREAKING_UP`(F07 유지) → ACCEPT 계약 성립 시에만 `COMMIT F02`. 실패하면 F07 유지 + 전이 이력에 FAIL 만 기록. 임계는 Family 공통 상수로 굽지 않고 TF/구조/전략 또는 Lab 검증으로.
- **Context 규율**: namespace = `structure.* · momentum.* · volume_flow.* · relative.* · event.* · valuation.* · quality.* · special.*`(예 `momentum.bullish_divergence`, `volume_flow.contraction`, `relative.sector_leader`) — 동의어 난립 금지. 모든 Context 는 `context_id · version · producer · observed_at · available_at · evidence_refs[] · confidence/quality`. **Context 는 해석, Evidence 가 정답지** — 해석기가 바뀌어도 당시 Evidence 로 재구성 가능. **승격 사다리**: `OBSERVATION →(반복성) CONTEXT_CANDIDATE →(L1 증분 가치) VALIDATED_CONTEXT →(L2 ablation) STRATEGY_INPUT →(L3 포트 효과) CAPITAL_RELEVANT`. 실패한 Context 도 archive(재발굴 비용 방지).
- **전략 컴파일러(제한 문법 → 검증 → 실행 계획)**: 전략을 자유 Python 함수가 아니라 제한된 선언(예: "60분봉 돌파 확정 → 15분봉 리테스트 관찰 → 지지 유지 시 진입 → 구조 이탈 시 무효화 → 승인 PM")으로 쓰고, 컴파일러가 ① 필요 데이터·피처 ② 피처 의존 관계 ③ 후보·시나리오·주문 상태 전이 ④ 재계산 트리거 사건 ⑤ 과거 검증 가능 범위 ⑥ 판단 기록 항목을 생성한다. **컴파일 시 거부(정적 검사 = Architecture Firewall)**: TF 없는 `5 bars` · 미확정 스윙 저점을 확정처럼 사용 · stop 없는 ACCUMULATE 에 손절폭 수량식 · 상위 TF 미완성 봉을 확정 봉처럼 · REQUIRED unknown 을 숫자로 계산 · 서로 다른 가격 조정 기준의 entry/stop 비교 · 미래 timestamp 참조 · 미선언 capability 사용 · broker write 호출 · `unknown_policy` 미선언 REQUIRED 입력 · PM owner 미정 · invalidation 없음 · horizon 없음 · 수치 단위 불일치 · 미지원 execution semantic · 순환 의존 · 버전 없는 패키지. 등록 시 상속·기본값을 펼친 **최종 적용 정책**을 출력한다(값이 숨지 않게). 문법은 현재 플레이북을 정확히 표현하는 범위에서 출발, 표현 불가 전략이 나올 때만 명시적으로 확장. = DDOL-X 로드맵 M3(Strategy IR + native VM).
- **실행 엔진 하나, 환경만 교체**: `이전 상태 + 이번 사건 + 당시 볼 수 있었던 데이터 → 다음 상태 + 행동 요청 + 판단 근거`. 전략 내부에서 **현재 시각 읽기·외부 API 호출·타 전략 상태 수정 금지**(시간·데이터는 엔진이 공급, 주문은 요청으로만 반환). 백테스트·섀도우·실전에서 바뀌는 것 = 사건 입구·시간 진행·집행 어댑터·체결 생성자. 순수 계산은 병렬, **계좌 상태 확정만 순서 보장**(읽은 데이터 판본 기록 · 자본 배정 시점에 계좌가 바뀌었으면 재평가 · 체결 통지 후에만 보유 변경 · unknown 은 대조 후). 계좌 독립(§1) 그대로 — 시장 데이터·계산은 공유, 자본·예약금·주문·포지션은 계좌별.
- **첫 설계 검증(S7 acceptance)**: S04 SWING_BREAKOUT 과 ACCUMULATE 를 **같은 계약**으로 억지 예외 없이 표현하고 ① 스캔~청산이 백테스트·섀도우에서 같은 패키지로 실행 ② PM 만 교체 시 별도 실험으로 기록되고 최초 차이 지점을 설명 ③ 비활성화해도 기존 포지션은 원래 정책 ④ 부분 체결·재시작·중복 사건에도 수량·자본 일관 ⑤ 데이터 부족 구간은 검증 가능 범위를 표시 — 5건 통과. **Plug-and-Play 검사(새 전략 W_NEW 추가 시 PASS 조건)**: Scanner Core·Candidate Registry·Capital Brain·Execution 소스 diff = 0 · 기존 전략 Golden 출력 변화 = 0 · W_NEW disable 후 추가 전과 의미 동치 · optional 데이터 결손 시 선언된 `unknown_policy` 밖 행동 = 0 · **숨은 결합 5**: 전략 등록 순서 순열 불변 · 활성 플러그인 집합 순열 불변 · 공유 피처 출력이 소비자 수에 불변 · 캐시 warm/cold 의미 불변 · 병렬/순차 의미 불변(최적화가 의미를 바꾸면 실패). **복구 벤치 R1~R5**(S7·S4 acceptance): R1 재시작+원장 replay · R2 브로커 divergence reconcile · R3 provider 장애 복구 · R4 부분 체결 복구 · R5 손상 스냅샷 fallback — 각각 복구 시간·상태 parity·중복 주문 0.

### 3-6. 시장 맵 · 테마 taxonomy · 협력사 발견 경로 [목표 — 대표님 2026-09-19]

**목적(대표님 원문)**: "어떤 종목이 어떤 섹터와 연관되어 있는지 파악 … 유망한 섹터와 연관된 종목 … 잘나가는 섹터·실적 좋은 종목들과 협력하는 소형 회사들 분석 … 시총 큰 애들보다 시총 작은 성장하는 회사들이 수익 극대화하기엔 더 좋으니까". §0 엣지 표(기관이 못 들어가는 크기·소외주·무커버리지)와 같은 방향이다.

**taxonomy 3층**(`data/knowledge/theme_taxonomy.v1`, Brain KG `business_relationship` 층):

| 층 | 내용 | 규모 | 생산 | 갱신 |
|---|---|---|---|---|
| T2 섹터 | 전 종목 섹터·업종 | ≈8,500 | 자동(KIS 마스터·NASDAQ 12섹터) | 마스터 신선화와 동일 |
| T1 테마·역할 | 가치사슬 테마 ≈30 은 **seed 이지 lock 이 아니다**(대표님 2026-09-20: 30 → 80 → N 으로 늘어도 Strategy ABI 변경 0). 소유 = Data/Knowledge Taxonomy Registry(ABI 와 분리): stable `theme_id` · versioned name/alias/membership · provenance. 예: 메모리·HBM·데이터센터·AI 인프라·전력·전력기기·원전·해양·우주·방산·로봇·바이오 … × 종목별 **역할**("HBM 공급"·"변압기"·"발사체") | ≈3,000 멤버십(seed) | 조사원 + LLM 추출(DART 사업보고서·EDGAR 10-K business 절 → 구조화, LLM = CONTEXT_ONLY 생산자, lead 검증) | 월 1회 + 공시·뉴스 트리거 |
| T0 관계 간선 | 공급사↔고객·경쟁·동일 가치사슬(엔비디아–SK하이닉스–한미반도체) | 수백 | 공시·10-K 실명 고객/공급사 + 산업 리포트. KR 공시는 주요 매출처를 "A사"로 익명화하는 경우가 많아 부분 커버 | 공시 트리거 |

- 모든 멤버십·간선에 PIT 4시각 + 승인 + 판본: `occurred_at`(관계가 성립한 시점, 예: 공급계약 체결일) · `available_at`(공개된 시점, 공시 접수 시각) · `ingested_at`(우리가 수집) · `approved_at`(대표님 확정) · `revision` · `confidence` · `source`. **리플레이 2모드**(아스트라 ⑦): `운영 재현`("그날 우리 시스템은 왜 그렇게 판단했나") = `approved_at ≤ decision_at` 인 판본만 · `과거 전략 연구`("이 규칙을 당시 공개 정보로 돌렸다면") = `available_at ≤ decision_at` 인 **공개 판본** + 명시적 가용 시각 가정 — 결과에 "오늘 설계한 규칙을 과거 공개 정보에 적용한 연구" 라벨을 붙이고, 과거 공개 판본을 확보 못 한 구간은 검증 불가로 표시한다. 승인 시각을 과거로 조작하지 않는다. (`occurred_at` 은 어느 모드에서도 판단 기준이 아니다 — 성립했어도 몰랐으면 없는 것.) 두 모드 모두 다시 `IDEAL_PIT_REPLAY`(available_at 기준 이상적 도착) 와 `DELIVERY_REPLAY`(실제 ingest 지연·순서를 재현) 로 나뉜다 — 후자가 없으면 "알 수 있었지만 늦게 받은" 사건이 판단을 바꾼 사고를 재현 못 한다(GPT 3차 §4). 공시로 새 관계가 확인되면 간선은 `GRAPH_EDGE_CREATED/REVISED` 이벤트로 새 revision 이 되고 이전 판을 덮어쓰지 않는다.
- 재분류는 자동 확정하지 않는다: 공시·뉴스 → "재분류 후보" 큐 → 대표님 한 번 확정(= Human Decision Ledger 와 같은 원장). 시장 반응으로 학습하는 `empirical_transmission`(§9 전파 맵·DAT-15)은 이 층과 분리 저장.
- **검색식** = 멤버십 집합의 교집합·합집합 + 시총·거래대금·RS·등급·보유 여부 필터. 8,500 행이면 클라이언트(DuckDB-WASM)에서 10ms 미만. 결과는 `THEME_SCREEN` 유니버스(§3-1)이거나 화면 탐색용.
- **줌 = 시총순 기본**(줌아웃 = 테마별 시총 상위 N, 줌인할수록 N 증가), 정렬 토글 = 시총 / RS / 거래대금 / 후보 등급 — 소형 주도주가 묻히지 않게.

**협력사 발견 → 행동 경로(대표님 2026-09-19)**: `맵에서 "협력사네?" → 클릭 → 사이드 패널(품질·수급·공시·차트) → 판단` 뒤 세 갈래뿐이다.
1. 괜찮다 → **WATCHLIST**(Registry, 논지·재검토 시점 기록)
2. 셋업이 형성되고 시나리오가 생성된다 → **후보**(플레이북 발화·채점·등급·HARD_GATE 전부 통과해야) → 진입은 §5 규칙
3. 자리는 아니지만 탄탄하다 → **WATCHLIST 에 두고 자리를 기다린다**(별도 모아가기 경로는 2026-10-06 폐지, §7-2 — 장투는 진입 뒤 관리의 결과)

**금지**: "리더의 협력사라는 이유만으로 매수" — 테마 추격. 유동성 바닥·HARD_GATE·등급은 그래프와 무관하게 그대로이고, §0 반증(커버리지가 붙는 순간을 노리기 금지·tipping)도 그대로다. 그래프는 **찾는 속도**를 올리는 도구이지 근거가 아니다.

### 3-7. 급등주 포착 · 확률 등급 [목표 — 대표님 2026-10-06, 계획 = PLAN STR-29 · 측정 = MEA-17 · 첫 태그 = DAT-27]

**대표님 원문**: "우리 목표는 우리 감출기로 그날 상한가 가는 종목, 일주일내 상한가 및 몇십프로 오르는 종목 몇백프로 오르는 종목 국장,미장 상관없이 싹 다 잡아내고 진입까지 할 수 있게 하는 거야. 그런 종목들에 대한 점수도 정확하게 잡혀야 해. 점수보다는 등급으로 하자, 점수를 구간으로 나눠서." · "반영 못한 데이터들은 약간의 설명을 해주는 느낌으로 비율이 1에 근접해지도록" · "실제 진입판정 나고 수익 먹는 거까지 승률 100퍼가 되도록 가는 걸 목표로" · "이거 따로 저거 따로 해서 안 키고 그러지 말고 섀도우니까 그냥 융합해서 돌리면서 테스트".

- 표적 = 사전 고정 라벨(MEA-17): KR 당일 상한가·5세션 안 상한가·+30/50%(5세션)·+100%(20세션)·+200%(60세션), US 는 가격제한이 없으므로 당일 +20% 와 같은 창.
- 점수 = 결정 시점 특성으로 낸 P(라벨), **등급 = 보정된 확률 구간**(구간마다 n·정밀도·잡는 몫 게시, §11 Calibration Registry). 승률 100% 는 측정 목표가 아니라 방향이다 — 측정 목표는 상위 등급 정밀도와 잡는 수를 같이 올리는 것이다(승률만 좇으면 §0 의 수익원인 오른쪽 꼬리를 자른다).
- 수집만 하고 판단에 안 쓰던 데이터는 놓친 사건을 설명하는 특성으로 하나씩 더하고, 홀드아웃 증분 개선이 있을 때만 남긴다(§11 trial 원장).
- 융합 = 기존 후보 태그·tag_edge·등급·패키지 경로에 붙여 Shadow 에서 함께 돈다. 권한은 §11 사다리(관측 → Shadow 발견·가상 진입 → 사이징 → live) 그대로.
- 결정 대기: 당일 상한가 포착은 장중 발견·장중 진입 트리거가 필요하고 §5-1 추격 강등과 부딪친다(STR-29 (a)).

## 4. 시나리오

| 항목 | 규칙 | 상태 |
|---|---|---|
| 좌표 6축 | entry · stop · target · invalidation(가격+어휘) · wait 라벨 · expiry. 전부 **진입 전** 결정 가능해야 큐 적재 | 스윙 7행 stop·target 이 플레이북 구조에서 나온다 [코드 `trade_plan.playbook_coordinate_rules` + import-time 완전성 가드 — 구조 스톱 선언 ∧ 진입 앵커와 분리 ∧ ATR 은 widen-only 하한]. S06·S07 대체 구조(base_low) 배선·눌림 3행은 C4 존 하단과 선언 구조 중 깊은 쪽(`resolve_plan_stop_floor`). 판정 YES/WATCH/DISCARD = `invalidation.ScenarioVerdict` [코드]. 단타 4행 삭제(STR-3) 후 이 가드는 **전 playbook 을 덮는다** [코드] |
| 큐 적재 hard gate | playbook grant + entry + stop 필수. skip 사유 4종(no_primary_playbook·unregistered_playbook·no_entry_or_stop_coords·degenerate_geometry). target 부재 허용(trail_mode) [코드] | 유지 |
| stop 소유 | 셋업이 소유: ORB=orb_low · 눌림=support_zone_lo · 돌파=base_low(멀티TF 최근접 지지존 하단), ATR 하한 widen-only [코드 W2-4/5] | 유지. 계획 스톱 거리 p50 1.25 ATR |
| 무효화 어휘 | 셋업 소유 11행 분기표, `structure_break_intraday` 기준선 = 셋업 구조 레벨 [코드] | 유지 |
| TTL → Horizon | 큐 TTL = **5 거래일**(거래일 캘린더 기준·휴장 건너뜀 [코드 `scenario_queue._TTL_TRADING_DAYS_BY_STYLE` = {SWING: 5} · env `SCENARIO_TTL_TRADING_DAYS`]). TTL 은 **미체결 시나리오에만** 적용된다 — 진입 전 셋업의 유효기간이지 보유 시간 규칙이 아니다(2026-10-06 보유 시간 규칙 폐지 뒤에도 유지, §7). 체결 후 포지션에는 시간 규칙이 없다. [목표: 이 값은 골격 상수가 아니라 **SWING 플레이북 패키지가 선언하는 Scenario Horizon 기본값**이다(§3-5 시나리오 생성 항). Candidate 종료 = Horizon 만료 ∨ 구조/기회 유효성 상실 ∨ 근거 신선도 상실이며, Horizon 도달 시 사후 연장 없이 새 근거면 새 인스턴스 — 코드 S8 A: `CandidateState` 유일 terminal `CLOSED` + `terminal_reason` 7종(HORIZON_EXPIRED·STRUCTURE_LOST·EVIDENCE_STALE·THESIS_INVALIDATED·GRADE_DEMOTED·SUPERSEDED·LOT_CLOSED — 진입한 lot 이 끝나면 후보도 닫아 같은 쌍의 재발굴·패키지 교체를 열어 둔다, 검수 C X1 2026-10-13) + `ended_at` 영속, `candidate_id` 는 `instrument:strategy:discovery_epoch` 형식으로 revive 불가(IN-0013)] | DAY 1 거래일 행은 STR-3 과 함께 삭제됨 [코드] |
| 추격 금지 | `EntryZone` 상방 = 트리거 ~ 트리거×(1+chase_cap). BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0% [코드, prior → STR-7 재교정] | 유지 |
| 워치리스트 | 자리 안 온 유효 시나리오는 잔존. **만료 = 논지 무효화 ∨ TTL ∨ 등급 C 강등**. 만료 사유 영속. [목표: Registry WATCHLIST 수명(§3-1) — Horizon 종료 시 기존 시나리오를 사후 연장하지 않고, 새 근거가 있으면 새 Scenario 인스턴스를 만들어 provenance 를 끊는다] | 유지 |
| rescue | 장중 재산출은 match-set REJECTED 셋업 제외 [코드 2026-09-08 수리] | 유지 |
| revision · horizon [목표] | Scenario 는 immutable/versioned 객체: `scenario_id · revision · originating candidate_id · horizon(intraday/days/weeks/months) · 좌표 6축 · policy_version`. 강화·약화·무효화는 revision 이벤트(`SCENARIO_STRENGTHENED/WEAKENED/INVALIDATED`)로 남기고 덮어쓰지 않는다. 포지션은 `originating_scenario_id/revision` 에 단일 귀속(PLAN LIVE-7) | Brain `00 §4`·`14` |

### 4-1. 무효화 모델 · 손절 · 사다리 대역 · 집중관찰 [목표 — 대표님 2026-10-04 확정, 구현 = PLAN STR-27]

**대표님 원문(2026-10-04)**: "무효화라는 게 확실하면 청산이 맞고(평단 밑이라면 손절 청산, 평단 위라면 익절·본절 청산) 무효화라는 기준을 시나리오에 타당하게 잘 세워놔. 그 종목이 어떤 스캔전략으로 나왔는지, 어떤 차트패턴이고 뭐하는 종목인지 등등 … 그냥 무지성으로 하면 분할진입 싹 다 거절되고 무효화되어버린다. 당연 가격 하락할 때는 지표 안 좋게 뜨는 게 당연할 건데" · "초기 손절은 진입이 무효화되는 지점 … 그 지점을 손절선으로 잡고 들어가, 좀 널널하게 잡고 들어가서 그 안에서 3차까지 더 진입할 생각 … 너무 타이트하게 잡아도 들어갈 종목이 없어지고 너무 널널하게 잡아도 기회비용이 날아간다 … 바로 위가 익절선이라고 손익비 안 좋다고 안 들어가는 게 아니라 확실하면 들어가서 먹고, 추세 좋으면 그냥 홀딩하고 본절 올리고" · "포지션 관리 도중에 가격이 집중관찰 구간에 도달하면 그때 집중관찰 … 별문제 없으면 놔두고 … 스캔전략 시나리오마다 다르게" · "피라미딩 파라미터 전략 패키지에 넣자".

**원칙 — 기준선 하나를 모두가 공유한다.** 시나리오마다 무효화 기준선 **X**(= "이 시나리오가 틀렸다"고 말할 수 있는 구조 지점) 하나를 진입 전에 정한다. 손절·사다리·조기청산·보유 중 무효화는 전부 같은 X 를 본다. **X 위의 하락 = 정상 눌림(2·3차 매수 구간)**, **X 의 확인된 이탈 = 무효화**. 가격이 내려갈 때 나빠지는 지표(RSI·VWAP 이탈·RVOL·기울기·역신호)는 **단독 무효화·leg 거절 사유가 아니다** — X 이탈 확인의 보조 증거로만 쓴다.

| 층 | 정의 | 동작 |
|---|---|---|
| 무효화선 X | 플레이북이 선언하는 구조 레벨(아래 표). 진입 시 동결, 하향 이동 금지(사다리 체결이 X 를 내리지 않는다) | X 위 = 시나리오 유효 |
| 확인 이탈 | 패키지 선언 확인 TF·봉 수로 X 아래 **종가 마감**(기본 D1 종가 1개 · 버퍼 50bp [U], 소형·고변동 tier 는 확인 버퍼 bp 를 키움 [U]). **판정 시점 근사**: 그날 청산까지 하려면 종가 확정 전에 판정해야 하므로 KR = 종가 단일가(15:20~15:30) 직전 마지막 체결가, US = 정규장 종료 5분 전(15:55 ET, 조기폐장일은 그날 종료 5분 전 — 세션 엔진 캘린더) **고정 시점 1회**의 최신 체결가로 D1 종가를 근사하고 남은 5분에 청산 주문을 낸다(창 안 첫 이탈 체결로 확정하는 장중 터치 판정 아님)(근사 오차는 다음 날 실제 종가와 대조해 기록, [U]). VI 로 종가 단일가가 연장되면 연장 종료까지 | **EXIT_BY_AVG** |
| 하드 손절 H | 구조 손절 X − 쿠션, 단 신규 계획은 **H = min(X − 쿠션, E − 1.0 × 일봉 ATR)** — 구조 손절이 E 에서 일봉 ATR 1.0 보다 가까우면 E − 1.0 ATR 로 내린다(정민님 2026-10-22: 얇은 존의 구조 손절이 하루 노이즈 안에 들던 것을 막는 바닥. 폭 상한 안에서만 내리고 구조 손절보다 위로는 가지 않는다, PB-MOM 은 바닥 없음) [코드 `rust/stock-strategy/src/swing_ladder.rs` `INITIAL_STOP_FLOOR_ATR_PPM`·`initial_stop`, `rust/stock-host/src/composition/plan.rs` `plan_stop`]. 쿠션은 패키지 선언(틱·스프레드·변동성 tier 스케일 [U]) — 현재 값은 사다리 V2 판(S03S·S06·S09 1.5.0 이상, S04 1.9.0 이상 등)의 **0.25 ATR**, 옛 판(V1 사다리 핀)은 0.5 ATR [코드 `strategies/packages/S04_SWING_BREAKOUT/1.10.0/strategy.toml:238`]. 쿠션은 "좀 널널하게"의 몫이며 장중 꼬리에 털리지 않게 하는 여유다. **사이징 분모(1R) = 계획 평단 − H** | 장중 체결가 H 터치 = 확인 대기 없이 보호 청산(급락·갭 보호). raise_only 불변 |
| EXIT_BY_AVG | 무효화 확정 시 평단 대비 위치로 분기 | 평단 아래 = 손절 청산 · 평단 이상 = 익절/본절 청산(전량). 보호 SELL 은 kill 밖(§8) 유지 |
| 이벤트 무효화 | §7-1 ⑤ block 5종 공시 | 즉시 보호 청산(기존 경로) |
| 시간 무효화 | 미체결 시나리오 = Horizon(§4 TTL)만. **보유 중 시간 무효화 없음**(time-stop 폐지, 2026-10-06 §7) | — |
| 약화(무효화 아님) | 지표 악화·섹터/테마 약세·돌파 후 트리거 아래 재진입(돌파 실패 징후)·warn 공시(감자·유증) | `SCENARIO_WEAKENED` revision 기록 + 집중관찰. 신규 leg 동결은 warn 공시만(패키지가 다른 동결 조건을 선언하려면 검증 표본 후) |

**플레이북별 X (스캔 전략 · 차트 패턴)** — X 는 진입 앵커와 분리된 구조 레벨이어야 하고(§4 좌표 가드), 구조가 없으면 시나리오를 만들지 않는다(ATR 만으로 X 날조 금지).

| 플레이북 | X | 정상 눌림 대역(사다리 자리) | 비고 |
|---|---|---|---|
| S04 SWING_BREAKOUT | 돌파한 **베이스 존 하단**(멀티TF 최근접 지지존 하단) | 트리거 리테스트 → 베이스 상단~중단 | 돌파 후 트리거 아래 재진입은 약화이지 무효화가 아니다(현 `entry.invalidate` "터치 후 M15 종가 < T×0.995" 폐지) |
| S03s SWING_PULLBACK_BUY | 매수 지지존 하단 | 지지존 상단~중단 | MA200 위 전제는 진입 게이트, 보유 중 MA200 일봉 이탈은 약화 |
| S06 SWING_TREND_FOLLOW | 지지존 하단과 직전 확정 스윙 저점 중 깊은 쪽 | 추세 지지(MA·스윙 저점) 위 | |
| S09 VALUE_PULLBACK_BUY | 투매 소진 저점 | 리클레임 레벨~소진 저점 위 | |
| S10 WYCKOFF_SPRING | 스프링 저점(거짓 이탈 최저점) | 리클레임 레벨~레인지 하단 위 | 레인지 하단 재이탈 자체는 정상(스프링 재시험), 스프링 저점 종가 이탈 = 무효 |
| S07 EVENT_GAP_FILL | 갭다운 당일 저점 | 갭 리클레임 레벨 위 | |
| S08 EVENT_CONTINUATION | 이벤트 직전 베이스 하단(없으면 이벤트 봉 저점) | 돌파 레벨 리테스트 | |
| S04R SWING_RETEST(STR-31) | 셋업 X — B1 = 돌파 전 20봉 저점, B2 = 전환 존 아래 다음 유효 지지존 하단(없으면 전환 존 하단, STR-24 — 셋업 규칙 `.4` D-2). 단 그 X 위 계획 손절(E − H)이 패키지 폭 상한(현 V2 판 20 %, 옛 판 8 %)을 넘으면 전환 존 하단(규칙 `.5`, D-2 개정) | 리테스트 레벨(E = B1 돌파한 55봉 고가 · B2 전환 존 상단) ~ X 위 | E 지정가는 E 위로 가지 않는다(T4, 미체결이면 다음 세션 다시) |
| S09 D3 하락추세 지지선 분할(STR-31) | 진입 존 아래 다음 유효 지지존 하단(없으면 진입 존 하단, STR-24 — 셋업 규칙 `.4` D-2). 단 그 X 위 계획 손절(E − H)이 폭 상한(사다리 프로필 쌍은 프로필의 30 %, 아니면 패키지 상한 — 현 V2 판 20 %, 옛 판 8 %)을 넘으면 진입 존 하단(규칙 `.5`, D-2 개정) | 존 상단(E) ~ X 위 — 균등 3분할 E · ⌊(E + X)/2⌋ · ⌊X + (E − X)/4⌋ | 전제 = 하락추세(SMA50 < SMA200 ∧ 종가 < SMA200) ∧ Active·touches ≥ 2 존. 사다리는 발견 때 고정 |

**셋업 패키지(STR-31)의 X** — 위 플레이북 행의 X 대신 **셋업 자신의 X**(셋업 규칙 `.4` 정의서 `docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md` §3 — `docs/research/2026-10-04-scan-setups/README.md` §2 표의 X 열을 원전 기준으로 다시 정한 것, 리드 97 결정 D-7 2026-10-11)를 쓴다 — 셋업이 곧 구조다. 팩토리 `SETUP_SCENARIO_FACTORY_V1` 이 X 를 틱 아래로, E 를 틱 위로(T4 는 아래로)
반올림하고 H = X − ⌈쿠션 × 일봉 ATR⌉ 를 놓으며(쿠션 = 패키지 `hard_stop_cushion_atr`, 현 V2 판 0.25 · 옛 판 0.5), (E − H) > `stop_width_cap_pct`(패키지 선언 — 현 V2 판 20.0, 옛 판 8.0; 사다리 프로필 쌍은 프로필의 30 %) 면 시나리오 단계에서 `STOP_TOO_WIDE` 로 닫았다(진입 뒤가 아니라 만들 때) — **2026-11-03 개정(정민님 "다 권장대로")**: 닫지 않는다. 상한은 X 를 고르는 기준(밴드 규칙·지지 시나리오)으로만 남고, 마지막 E − H 가 상한을 넘으면 시나리오를 그대로 만들고 `stop_over_cap` 으로 기록한다(시나리오 메모·계획기 결정 링크 `stop_over_cap`·`stop_width_ppm`·`stop_width_cap_ppm`). H 는 그대로 보호 손절이고 수량은 1R ÷ 주당 위험뿐이다(감액 곱수 없음, 1주 미만이면 `CAPITAL_DENY`) — 10-13 연구에서 넓은 손절 변형이 DEV 에서 이기고 VAL 에서 음수로 돌아선 만큼 거절 대신 측정한다 [코드 `rust/stock-strategy/src/lifecycle/factory/v2.rs` 머리표 `H`·`width` 행, `strategies/packages/S03S_SWING_PULLBACK_BUY/1.6.0/strategy.toml` `hard_stop_cushion_atr`·`stop_width_cap_pct`·`ladder_profile_stop_width_cap_pct`]. **사다리 V2 판의 X(FIX-1025 H1, 정민님 2026-10-25 "손절선이 타이트")**: 눌림·돌파·돌파 눌림·리테스트 시나리오(PULL·BRK·BRK-PB·RET)는 X 를 E 아래 **가장 가까운 강한 지지 밴드**(일봉·주봉 밴드, 강도 ≥ 4.159 = 6 ln 2, 깨진 밴드 제외, 상단이 E 이하)의 하단 − 확인 버퍼(패키지 `invalidation_confirm_buffer_bps`, 현 판 50 bp = 0.5 %)로 하고(H 는 거기서 쿠션을 더 뺀다), E − H 가 일봉 ATR 1.0 에 못 미치면 다음 아래 강한 지지로 내려간다 — 강한 지지가 없으면 변형 자신의 X(위 규칙). 그 위에서 E − H 가 **주봉 ATR 1.5 배**를 넘으면 "위험 대비 자리 아님"으로 진입하지 않았다(`SCENARIO_STOP_BEYOND_WEEKLY_RANGE`) — **2026-11-03 개정**: 거부하지 않고 `stop_beyond_weekly` 로 기록한다(주봉 ATR 을 모르면 거절하지 않고 알 수 없음으로 기록, 그대로). 반전(REV)은 셋업 자신의 X, 모멘텀(MOM)은 앵커의 무효화를 쓴다 [코드 `v2.rs:73-83` `STRONG_SUPPORT_MIN_STRENGTH_MILLI`·`STOP_MIN_DISTANCE_ATR_PPM`·`STOP_MAX_WEEKLY_ATR_PPM`, 머리표 `H under the weekly structure` 행]. 진입 전 X 확인 이탈 또는 H 터치는 후보 무효화(`setup_x_broken` → THESIS_INVALIDATED). X 하나를 손절·사다리·조기청산·보유 중 무효화가 함께 보는 원칙은 같다.
**지지 시나리오(TRADING-PIPELINE §7-3, 정민님 §19 ⑥ · 리드 46 L2, 2026-10-13 승인)** — 플레이북 팩토리(V2) 패키지만: (a) 돌파 계열의 X 가 돌파 구조보다 깊어 폭 상한에 걸리면 돌파 시나리오가 아니라 처음부터 **눌림·지지 시나리오**(`SCENARIO_BREAKOUT_TO_SUPPORT`)로 만든다 — 구조 하단 아래 지지 존 중 가장 강한 것(같으면 더 깊은 것), E = 존 상단 · X = 존 하단 × (1 − b) · H = X − 쿠션 × ATR, PB-PULL·T4(E 지정가), 원래 돌파 정의는 출처로 남는다("돌파로 발굴, 지지로 진입"을 따로 센다) — **2026-11-03 개정(OVERHAUL-1103 O-5)**: 이 전환을 없앴다(017890 55일 돌파 16,420 → 지지 지정가 11,150, −32 %). 돌파는 자기 E·X·H 를 그대로 두고, 상한을 넘는 손절은 위 개정대로 `stop_over_cap` 으로 기록하고 1R 로 수량을 잡는다. 옛 행의 `SCENARIO_BREAKOUT_TO_SUPPORT` 는 읽기만 한다 [코드 `v2.rs` 머리 문서 "Support scenarios"]. (b) 진입 전 X 의 D1 종가 이탈(`setup_x_broken` 의 종가 조건)은 후보를 닫지 않고 **다음 지지 존 개정**(`SCENARIO_NEXT_SUPPORT`, 옛 X·최근 종가 아래 존)으로 받는다 — 카드는 PULL 표로 다시 채점(0.35 문턱 다시 적용) · 개정 깊이 기록(가중 0) · 큐 만료는 개정 시각부터 다시 센다(보유 시간이 아니라 진입 전 시나리오의 수명). **2026-11-03 개정(OVERHAUL-1103 O-5)**: 진입 자리가 되는 존은 최근가와 천장 중 낮은 값 아래 일봉 ATR 3 배(`SUPPORT_REACH_ATR_PPM`, 사전등록 기본값 — 1.5·2·3·4 를 측정으로 비교) 안의 존뿐이고 그보다 깊은 존은 손절·무효화 기준일 뿐이다(Osler 2000: 지지 강도 등급은 쓸모없고 반등은 작고 짧다 · Bulkowski: 되돌림은 돌파 위 약 8 % 에서 시작) — 그 안에서 가장 가까운 존, 다음 상한에 맞는 존, 다음 강한 존 순. 지지 시나리오의 대기 라벨은 패키지 라벨이 아니라 눌림의 `SUPPORT_WAIT` 다. 닿는 존이 없으면 이전처럼 무효화, H 터치는 그대로 무효화. 지지 시나리오에는 스타터가 없고 돌파 관리(실패 돌파·BRK-PB 개정)도 없다 — 관리·핵심 무효화는 PB-PULL 의 것. 개정의 영속 = runtime.sqlite 세대 25(같은 시나리오의 다음 개정만 허용, 바뀐 개정은 append-only 이력).

**종목 성격("뭐하는 종목")** 은 X 를 바꾸지 않고 **확인 강도와 쿠션**을 스케일한다: 시총 tier·실현 변동성 → 쿠션·확인 버퍼 bp, 업종·테마 약세 → 약화 이벤트(관찰). 업종 신호를 무효화 HARD 로 올리는 것은 §11 측정 뒤.

**사다리 대역 (진입 · 평단 · 손익비)**
- 불변식 **H < X < 모든 leg < 진입 앵커**. X 아래 leg 는 배치하지 않는다(그 체결이 곧 무효화 구간이므로).
- **사다리 V2 판(`SWING_INVALIDATION_LADDER_V2`, FIX-1025 H2 · 정민님 2026-10-25 "분할 개념이 없다" — S03S·S06·S09 1.5.0 이상, S04 1.9.0 이상 등 현 판)의 기하**: 트랜치 = 스타터(L0) + 사다리 최대 2개, 앵커 위 본진입 없음(앵커 위 추가는 불타기 몫). 1차 = 최근접 지지 중 **X 이상이면서 L0 보다 0.75 ATR 이상 아래**, 없으면 max(L0 − 1.0 ATR, X). 2차 = 1차 아래로 같은 규칙 — 지지가 없으면 max(min(L0 − 2.0 ATR, 1차 − 0.75 ATR), X). 모두 틱 격자 아래로 내리고, 위 트랜치보다 0.75 ATR 이상 내려가지 못하는 다리는 그 아래 다리와 함께 놓지 않는다. 가격 엄격 하강 · 수량 비증가 · **X 아래 다리 없음**. 가중 **2:1:1**(스타터 2 + 못 놓은 다리 수, 다리 각 1 — 다리 하나면 3:1, 없으면 스타터 4 = 전량) [코드 `rust/stock-strategy/src/swing_ladder.rs` 모듈 문서 `SWING_INVALIDATION_LADDER_V2`(:80-98)]. 아래의 3:2:2:2 와 `place_ladder` 좌표는 V1 사다리를 핀한 판과 그 판에서 연 lot 의 규칙이다. 이 기하는 사다리 프로필이 다스리지 않는 진입의 스타터 + 사다리에 적용된다. 사다리 프로필 쌍은 아래 '사다리 프로필'의 별도 장치다 — 시나리오가 지지 밴드 상단에 정한 다리 가격(위 가격과 일봉 ATR 0.5 이상 간격 [코드 `v2.rs:88` `MIN_LEG_GAP_ATR_PPM`])과 금액 2:1:1(`plan.rs` `PROFILE_LADDER_WEIGHTS`).
- 트랜치(V1 사다리 판) = 스타터(leg 0) + 본진입(leg 1) + 사다리 2차·3차(§5-2 MAX_TRANCHES=3 = leg 1~3). 사다리 leg 좌표 = 앵커와 X 사이의 구조 레벨(존 상단·중단·리테스트 레벨). 계획 1R 의 트랜치 가중 = 패키지 선언(초기값 스타터:본진입:2차:3차 = 3:2:2:2 [U], 배치 가능한 트랜치가 3개 이하면 균등). 배치 가능한 사다리 leg 가 0개면 **스타터를 거절하지 않고** 스타터 1/3 + 본진입(트리거 확인) 2/3 의 2트랜치로 계획한다(추격 금지 유지 — 1R 전부를 스타터에 즉시 싣지 않는다) [U].
- 수량은 **전 트랜치가 체결된다고 가정한 계획 평단**으로 산출: Σ qᵢ × (pᵢ − H) ≤ 1R. 2·3차가 체결될수록 평단이 내려가 같은 1R 안에서 손익비가 커진다.
- **사다리 프로필(정민님 2026-10-12, 첫 적용 C3 국장 — STR-31 v1.15 §4 'C3 profile'; 정민님 §19 ⑤ 2026-10-13: PB-PULL T4 전 쌍으로 확장 — S03S 1.2.0 의 C2×2·C3·C4·D1·D2, S06 1.1.0 의 C6, S09 1.1.0 의 D3, L = NAV 4 % × 카드 등급 단계 — 10-19 V6 판부터 L = T-III 유형 표 100 bp(등급 B) × 등급 한 칸 × 섹터 역할, 아래 '결정 변경' ①)**: 패키지가 쌍별로 선언하면 그 쌍은 **계획 증가 수량 사다리**로 들어간다. 금액 가중(**2:1:1 — 1차가 가장 큼**, 정민님 2026-10-25 "1차 비중은 2:1:1"; 플래너가 패키지 선언과 무관하게 적용 `PROFILE_LADDER_WEIGHTS`(리드 10-22), 패키지 선언 `[1, 2, 2]` 는 다음 판(FIX-1025 C6(d))에서 `[2, 1, 1]` — 10-12 첫 판은 1:2:2 로 아래 다리가 더 컸고 위 '수량 비증가'의 예외였다) · 세 다리 가격·수량·H 는 발견 때 고정 · 1R 대신 **계획 손실 L**(`SWING_PM_V5` 판 C3 = 4 % NAV, V6 판 = T-III 100 bp × 등급 × 섹터 역할 — 세 다리가 계획가에 다 체결된 뒤 H 에서의 손실; 곱수 축·다이얼 미적용 [코드 `plan.rs` `size_profile_ladder` 앞의 `loss_ppm` 분기]) · 쌍별 손절폭 상한(C3 30 % [U])·종목 금액 상한(C3 30 % — 1·2·3차 합계와 개정 다리에 적용, 불타기는 예외: 정민님 2026-10-21) · 다리 수명: 1차 체결 전에는 시나리오 Horizon(프로필의 다리 창) 안, **1차 체결 뒤에는 시간으로 거두지 않는다**(정민님 10-06 "보유 시간 개념 자체를 버려", 리드 46 L1 2026-10-13 — 다리는 X·kill·존 돌파·PB-BRK 1R 에서만 거둔다) · 부분 체결된 다리는 끝난 것으로 보고 남은 수량은 놓아준다(`ladder_leg_partial`, v1 — 다중 주문 rung 은 v2) · 시가 단일가에 다리를 걸지 않고 X 아래 체결 없음 · **2·3차 몫은 새 진입 현금에서 미리 빼지 않는다**(정민님 2026-10-12 13:5x "그동안 남은 시드로 다른 종목 사고팔고") — 다리가 나갈 때 현금이 모자라면 살 수 있는 수량만 내고 그 다리는 끝(`ladder_leg_cash_short`), 같은 틱이면 열린 로트 다리가 먼저 · **T4 진입 보류**(같은 발언 "그 시점 판단 정확히"): E 접근 구간(E + 1 ATR 안 [U])에서 15분봉 3연속 하락 종가 ∧ 세션 RVOL ≥ 1.5(① 과 같은 신호)이면 1차를 내지 않고, 압력이 꺾인 첫 15분봉(직전 고가 위 종가 또는 저가를 갱신하지 않은 양봉) 뒤 다시 판정, 걸려 있던 미체결 1차 지정가는 압력봉에 거두고 해제 뒤 다시 냄 — C3 프로필은 켬, 다른 T4 쌍은 관측 전용, '보류 없이 E 에 샀다면'은 테이프(보류된 발화의 no-trade 행)로 오프라인 측정(STR-31 v1.15-b). 충동적 물타기 금지와 다른 점은 D3 와 같다(첫 체결 전 고정, 계획 밖 추가 없음, 진입 뒤 H 하향 없음).
- **결정 변경 2026-10-18 · 10-19**(FLOW §1-4 · §1-9): ① 계획 손실 L = NAV 4 % × 등급 단계(정민님 10-12) → **T-III 유형 표 100 bp × 등급 한 칸**(`SETUP_TYPE_RISK_TIERS_V1`: T-I 즉시 반응 150 · T-II 지정가 단일 125 · T-III 매집 사다리 100 bp, 등급 B 기준 [U] — 여기에 카드 등급 A 1.25 · B 1.0 · C 0.75 · D 0.5, 섹터 역할 선도 1.0 · 추종 0.5 를 곱해 **표 한 번 조회**로 정한다: 예 A·선도 T-I = 187.5 bp, B·추종 T-III = 50 bp) [코드 `rust/stock-host/src/composition/plan.rs:541`·`:583` `SetupType::base_ppm`, 등급 `rust/stock-strategy/src/playbook/score.rs:1957` `apply_tier`, 역할 `plan/role.rs:47` `FOLLOWER_PPM = 500_000`, `plan/impl/FLOW-1018.md` §1-4]. **10-19 V6 회차부터 선언됨**: 새 판 12개(S03S·S06·S09 1.3.0 · S04R·S08 1.2.0 · S04 1.7.0 · S07·S10 1.2.0 · S11 1.1.0 · S12·S13·S14 1.0.0)가 모두 `risk_budget_policy_ref = "SETUP_TYPE_RISK_TIERS_V1"` 이고, 사다리 프로필 판(S03S·S06·S09 1.3.0 · S12 1.0.0)은 `SWING_PM_V6` — 프로필은 모양만(쌍 · 시장 · 금액비 · 손절폭 상한 · 종목 상한 · 다리 간격 · 다리 수명), L 은 T-III 표에서 [코드 `rust/stock-strategy/src/policy_params.rs:202`]; 유형 표 없이 V6 를 쓰는 판은 컴파일러가 거부(`UNSUPPORTED_RISK_BUDGET`). L 4 % 는 1.2.x 이하 판(`SWING_PM_V5`)과 그 판에서 연 lot(진입 핀)에만 남는다. ② US 사다리 parity — 리드 결정 7(2026-10-12 '미장은 국장 Shadow 사다리 실측 뒤')을 정민님 10-14 parity 원칙('비대칭은 묻지 말고 메움')이 대체, **10-19 V6 판에서 `ladder_profile_markets = ["KR", "US"]`**(금액 1:2:2 그대로 — 10-22 부터 플래너는 2:1:1, 정민님 10-25 확정) [코드 `strategies/packages/S03S_SWING_PULLBACK_BUY/1.3.0/strategy.toml:227`·`:228`]. ③ 약한 종목의 모아가기 진입 없음 — 스토리 등급 B·C 인 사다리 쌍은 진입하지 않고 관찰 목록에 남는다(등급을 못 매긴 종목은 막지 않음) [코드 gate 행 `g19c3` `GATE_LADDER_STORY_WEAK`(gate.toml:887)]. ④ **T4 진입 보류 = 모든 T4 쌍**(2026-10-12 v1.15-b 'C3 프로필은 켬, 다른 T4 쌍은 관측 전용' → 10-19): V6 판의 `[entry] t4_hold = "ON"`(S03S·S06·S09 1.3.0 · S04R·S08 1.2.0 · S12 1.0.0, 두 시장) — 보류 창은 봉 개수가 아니라 시간(트리거보다 굵은 15분봉 차선) [코드 `rust/stock-data/src/structure/setup_entry.rs:80`·`:88` `hold_lane` · `rust/stock-host/src/composition/scan/entry.rs:342` `t4_hold`], 보류가 시작될 때 이미 걸린 단일 T4 진입 지정가는 거둔다 [코드 ladder 행 `l3` `ENTRY_HOLD_WITHDRAWN`(ladder.toml:55)].
- 미체결 DAY leg 는 **재무장**: X 유지 ∧ 시나리오 유효 ∧ Horizon 안이면 다음 세션 같은 가격으로 다시 건다. 갭이 leg 가격을 관통해도 무효선 X 위면 그 leg 를 버리지 않고 계획가 지정가를 바로 내어 더 나은 가격(시가 근처)에 체결하고, X 아래로 관통하면 체결을 발명하지 않고 버린다(정민님 X10 2026-10-13) [코드 manage `ladder_step`]. 정규장 끝 1분 전(KR 15:19)에 걸려 있는 leg 는 거둔다 — 종가 단일가는 X 아래 가격으로도 체결될 수 있다 — 이 철회는 DAY 만료와 같아 다음 세션 재무장 대상이다 [코드 `LEG_WINDOW_CLOSED`, 검수 C2]. 알려진 위험: VI 단일가 중 걸린 leg 는 거두지 않는다(같은 세션 재무장 경로가 없어 그날 leg 를 잃는 비용이 더 크다고 봄, 리드 46 2026-10-13).
- 본진입(트리거 확인) 뒤에도 남은 leg 는 유지한다(총 1R 안). 사다리 회수는 피라미딩 arm(§7-1) · 무효화 · kill 에서만. kill 때 걸린 leg 는 취소하고 미송신 계획 leg 는 보류하며, kill 해제 뒤 자동 재무장하지 않는다(사람이 멈춘 뒤의 재개는 새 판단으로).

**손익비는 진입 거절 사유가 아니다.** RR = (목표 − 계획 평단) ÷ (계획 평단 − H) 로 계산해 §5-3 `rr_mult` 곱수로만 쓴다. RR < 1.5 절대 floor 차단과 추격 강등 축 "RR < 2.0" 은 폐지. rr_mult = RR < 3.0 이면 0.5 · ≥ 3.0 이면 1.0 [U](1.5 미만도 차단 없이 0.5). 목표가 없는 플레이북은 rr_mult 1.0. 확실한 자리는 바로 위 저항이 있어도 들어가서 먹고, 추세가 좋으면 본절을 올리며 보유한다(§7-1 본절·트레일).

**종목 성격 스케일**: 쿠션·확인 버퍼·`STOP_TOO_WIDE` 의 시총 tier·변동성별 값은 처음엔 단일값([U])으로 두고, Shadow 거절·무효화 표본에서 tier 별 차이가 확인되면 패키지 새 버전으로 나눈다.

**손절 폭 상한**: `STOP_TOO_WIDE` 는 (진입 앵커 − H) 기준, 상한은 패키지 선언으로 옮기고 초기값은 8% 였다 [prior] — **현재 값(FIX-1025 C6(d) 리드 결정 10-25)**: 사다리 V2 판은 `stop_width_cap_pct = 20.0`(S03S·S06·S09 1.5.0 이상 · S04 1.9.0 이상 · S04R 1.4.0 이상 · S07·S08·S10·S11·S12 현 판 — 바깥 한계 20 % 는 `policy_params.rs:292`), 옛 판과 그 판에서 연 lot 은 선언한 8.0 을 유지한다. 위 H1 의 주봉 ATR 1.5 배 한도는 이 20 % 와 별개로 함께 걸리며, 대개 그쪽이 더 먼저 걸린다(패키지 주석 `S04_SWING_BREAKOUT/1.10.0/strategy.toml:242`의 설명 — 코드 불변식은 아님). 패키지 모델도 사다리 프로필도 없는 초안은 코드 기본 8 %(`MAX_STOP_WIDTH_BP`, `plan.rs:786`)에 걸린다. 1R 고정이라 넓은 손절 = 작은 수량 = 자본 기회비용이므로 상한 자체는 둔다(2026-11-03 부터 무효화 모델 판본에서는 거부선이 아니라 X 선택 기준과 기록선 — 위 개정). tier 별 분리는 Shadow 의 거절 사유 표본을 보고 정한다. **2026-10-12 개정**: 사다리 프로필 쌍은 프로필의 상한을 쓴다(C3 국장 30 % [U → R3 세분 M1], 바깥 한계 50 % — 정민님 ④ '50퍼 밑 지지선은 의미 없음'; 근거 R3 `docs/research/2026-10-12-stop-cap/RESULTS.md` C3 15–25 % +0.159 t 6.1 · > 25 % +0.099 t 3.0). **2026-10-13 개정(정민님 §19 ⑥)**: 플레이북 팩토리(V2) 패키지의 돌파 계열(PB-BRK·PB-BRK-PB·PB-MOM)은 X 가 돌파 구조 안(E − 0.5 ATR − 쿠션 이상)이면 상한 = max(패키지 상한, 12 % [U]) — 8 % 판에서는 12 % 로 넓어지고, 20 % 판(현 V2 판)에서는 패키지 상한이 이미 12 % 보다 커서 그대로 20 %; 그보다 깊으면 패키지 상한 — 다른 계열은 그대로 [코드 `v2.rs:71`·`:480` `cap_ppm.max(BREAKOUT_STOP_WIDTH_CAP_PPM)`].

**집중관찰 구간 (K)**
- 평소: 보유 lot 은 체결 틱(S1)으로 H 만 감시하고, 관리 격자는 닫힌 M15 로 돈다.
- 구간 = 각 레벨(H·X·leg·TP rung·트리거·존 경계) ± 근접폭(패키지 선언, 초기값 0.3 ATR [U]). 가격이 구간에 들어오면 `FOCUS_ENTER` 를 기록하고, 그 레벨 종류에 맞는 판단을 패키지가 선언한 상위 판단 TF(M15 진행봉·H1·D1 조회)로 한다 — X 근처 = 이탈 확인 vs 지지 확인 · leg 근처 = 체결 준비 · TP·트리거 근처 = 돌파/저항 반응. 문제 없으면 `FOCUS_EXIT` 만 남기고 행동 없음.
- §7-1 ① 선제손절은 **X 집중관찰 구간 안에서만** 평가한다(관측 단위·봉 수는 패키지 선언, 현행 M15 종가 3개 ∧ RVOL ≥ 1.5 를 초기값으로 [U]).
- **플레이북 로트**(STR-32 V2 패키지·PB-EVT 1.1.0)는 ① 선제손절과 ③.43 역신호 대신 **플레이북별 핵심 무효화**를 쓴다(정민님 §19 ⑨, 리드 46 2026-10-13 승인, PM_RULE `.4`, 코드 `playbook::pm::Invalidation`·manage `invalid_step`): 완료봉(M15·D1) 종가만 보고(꼬리 무시), 정의 하나 + 확인 하나, 행동은 손절 올림 · 남은 다리 회수(다음 지지 개정 연결) · 기록 셋 중 하나 — PB-BRK B2(돌파 뒤 3세션 안 피벗 + 1 ATR 위 종가 없이 피벗 아래 종가 → 돌파 띠 하단으로 올림) · PB-BRK-PB·PB-RET P2(눌림 거래량 비 > 1.5 → 회수) · PB-RET P3(M15 종가 2개 레벨 × (1 − b) 아래, X 유지 → 회수) · PB-PULL L1(체결 뒤 확인된 D1 저점 하향 + SMA50 아래 종가 → 회수) · L2(눌림 > 3 ATR, 다리 대기 중 → 기록만) · PB-REV R2(3세션 안 박스 하단 위 종가 없음 → 스프링 저점으로 올림) · PB-MOM M2(M15 종가 < 세션 VWAP ∧ RVOL < 1.0 → 진입봉 저가로 올림) · PB-EVT E2(D1 종가 < 갭 중간값 → 회수). X 종가 확인(§4-1 EXIT_BY_AVG)·H·실패 돌파(B1)·악재 공시가 청산이다. 옛 V4 로트는 ①·③.43 그대로.

**피라미딩 파라미터 (J)**: §7-1 불타기 값(arm MFE 1.0R · 최대 3회 · 직전 leg ×0.5 · conviction 문턱 1.2)은 전략 패키지 키로 옮긴다. 새 키는 새 정책 버전·새 패키지 버전(= 새 trial, §11)이며 기존 lot 은 진입 시점 패키지 핀을 유지한다. 리듀서의 최대 3회는 안전 상한으로 남고 패키지는 그 이하만 선언한다.

모든 [U] 값은 새 패키지 버전의 사전등록 파라미터이며 Shadow 표본(무효화 청산 net R vs 하드 손절 net R · leg 체결 뒤 회복률 · 재무장 체결률 · 집중관찰 진입 대비 행동률)으로 조정한다.

## 5. 진입

### 5-1. 게이트 원칙 — 안전은 게이트, 품질은 스케일러

- **A계열 안전 20종 [코드 risk/models.py] 중 손실 한도 성격 3종은 차단 폐지** — A8 일손실(`DAILY_LOSS_LIMIT_REACHED`)·A9 누적 DD(`CUMULATIVE_DRAWDOWN_LIMIT_REACHED`)·A13 총위험(`PORTFOLIO_HEAT`)은 표시·경고·회고 의제로만(정답지 v2, §8). **나머지 17종 = HARD_GATE 유지**: 정합성 6종(A4 손절선 존재·A2 데이터 신선도·A5 중복 진입·유동성 하한·A11 공시 하드블록·A1/A18 비상정지) + 운영 안전(A3 제안 무효·A6 보유 수·A7 총 노출·A10 자본값 정체·A12 청산 여유·A14 매매 팔·A15 세션 창·A16 종목 상태·A17 dirty·A19/A20 US 게이트). `max_positions` 는 기본 무제한(`None`, env `MAX_POSITIONS`) [코드]. ACCUMULATE 별도 진입 경로는 폐지(2026-10-06, §7-2) — 모든 진입이 같은 게이트를 지난다. [목표: 새 데이터·피처가 추가돼도 HARD_GATE 는 자동으로 늘지 않는다 — 정보 역할 = HARD_GATE / SOFT_EVIDENCE / CONTEXT / OBSERVATION, 승격은 전략 정의상 필수이거나 별도 검증 근거가 있을 때만]
- **B계열 품질 게이트 29종은 곱수로 전환 대상**. deny 원장 실측(2026-09-03~10, 104행): `rr_too_low` 61건(67.8%)·`not_sizable` 29건 [코드]. 전환 1순위 = `RR_TOO_LOW`(sleeve 최소 SWING 3.0 → **RR 을 사이징 곱수로**: RR 1.5~3.0 구간 0.5×, ≥3.0 1.0×, <1.5 절대 floor 차단 유지 **→ 2026-10-04 개정: floor 차단 폐지, RR 은 계획 평단·H 기준 곱수로만(§4-1)**), 2순위 = RVOL·거래대금 삼중 게이트 곱수 통합. 유지율 r 은 `gate_funnel.v1` 로 계측 후 결정 [코드].
- 확인 게이트(X-1·X-3): 돌파계열 발화 틱 RVOL ≥ 2.0 · 장중 누적 거래대금 ≥ 재교정 하한 · VI 발동/재개 60초 보류 [코드]. 유지. [코드 2026-10-05 기준 정렬(리드 결정): 분자·분모가 같은 원천·정규장·경매 제외 — RVOL 분모 = 정규장 거래량 최근 20세션 평균(선형 페이스·임계 유지), X-1 하한 = KR 시총적격 코호트의 정규장 거래대금에 같은 재교정 규칙(월 앵커), US 1,000만 USD × 종목 정규장 거래소 체결 거래량 비중 20세션 중앙값, 표본 부족 = NOT_READY(판정 불가) — `stock_strategy::x1_floor`·`composition/regular_sessions.rs`]
  - US 행(2026-09-26, 공통 엔진 `SESSION.ACTIVITY` — **2026-10-05 대체**: 하한 = 1,000만 USD × 종목의 정규장 거래소 체결 거래량 비중, `regular_volume_share_of_threshold` [코드 `stock_strategy::x1_floor`]): 장중 누적 거래대금 하한 = **1,000만 USD 고정**(`turnover_floor_basis = fixed_mode`, 재교정 없음) — §2 US 유동성 하한(legacy US 스캐너 `US_SCAN_MIN_ADV_USD` 기본값 1,000만 USD — 스캐너는 STR-25 S4 에서 삭제, 같은 값은 Rust `rust/stock-host/src/composition/derive.rs` 가 소유)을 KR 과 같은 방식(유니버스 일 유동성 하한을 장중 누적에 보수 적용, KR Rust = 세션마다 §2 재교정 하한 — 그 달 첫 세션에서 끝나는 20세션 표본, 세션 개장 시점에 알던 봉·시총으로 1값, 표본 부족 시 고정 50억 `fixed_fallback` [코드 `liquidity_floor.rs`, 2026-10-04])으로 재사용. legacy US 경로에는 장중 거래대금 게이트가 없었다(`us_intraday.py` 임계에 없음). RVOL ≥ 2.0 은 같은 규칙, VI 보류는 KRX 제도라 US 해당 없음 [코드 `derive.rs`].
- 활성화 조건은 PASS / FAIL / **NA(데이터 부재 = 절대 PASS 아님)** 3값. RVOL 은 tri-band(정규화 RVOL 롤링 백분위 65/45, cold-start 1.5/1.2, 절대하한 1.2/1.0): CONFIRMED → PASS, SOFT_ZONE → 상관 조건(예 SWING_BREAKOUT→level_respect) PASS 시만, WEAK → FAIL [코드]. 매수 직전 호가 스프레드 상한 = 중간가의 **50bp, 모든 종목 단일** [코드 `rust/stock-host/src/composition/plan.rs` `MAX_SPREAD_BP`] — 레거시 시총 tier 표(mega 25·large 30·mid 40·small/micro 50·미상 25bp, 미상 tier 의 VWAP 확장 22%)는 Rust 러너에 없고, tier 표는 Shadow 거절 표본이 쌓인 뒤 다시 본다(대표님 2026-10-08 "나머지도 쭉 권장대로" — `docs/research/2026-10-05-owner-decisions.md` #15 권고 ①·③, `plan/impl/strategy-conformance.md` 5.18). (2026-10-11 정정: 이전 문구 "미상 tier 는 … spread 25bps·VWAP 확장 22% [코드]" 는 레거시 코드 기준이었다.)
- **추격 강등 4축**(하나라도 참이면 IMMEDIATE → QUEUE 리테스트만): 상방 VI 최근 관측 · 점심 억제(돌파계열 11:30~13:00 KST) · 발화 틱 RR < 2.0(**2026-10-04 이 축 폐지 → §4-1**) · 상한가 5% 이내 [코드]. 돌파 기하 = 트리거 ~ 트리거×1.03 안이면 IMMEDIATE, 그 위 0.5% 까지 wait_trip, 넘으면 QUEUE(limit=트리거). 눌림 기하 = 지지존 상단 앵커, band 1.0% 안 resting LIMIT, chase 3% 안 QUEUE, 그 위 WATCH [코드].

### 5-2. 스타터 + 사다리 (대표님 "좋은 종목인데 자리 안 옴" 의 답)

진입 상태 [목표 Brain `03_ENTRY`]: `WATCH → ARMED → TRIGGERED → STARTER_PENDING → STARTER_FILLED → ADD_ELIGIBLE | INVALIDATED | EXPIRED` — 확인·차단·무효화·만료를 서로 다른 상태로 기록한다(현행 `ACTIVATED → ARMED → WATCH_TRIGGER/QUEUE_PULLBACK → TRIGGERED → RISK_CHECK → ENTER_*` 와 1:1 대응, 이름만 통일). Scanner 점수만으로 즉시 매수 금지. stale 시세는 계약대로 defer/block.

| 단계 | 조건 | 크기 | 근거 |
|---|---|---|---|
| 스타터(leg 0) | 후보 등급 A ∧ HIDDEN_GEM 또는 SWING_QUALITY/SEPA/MEGA 검색식 ∧ 비과열(EntryZone 안) → **즉시** | 계획 1R 의 **1/3**(V1 사다리 판; 사다리 V2 판은 스타터가 첫 트랜치로 2:1:1 의 절반 — §4-1 '사다리 V2 판의 기하') | 놓치지 않기 + 추격 안 하기 동시 성립. loose entry(grade A/B·비과열·근접밴드) 트랜치 1/3 [코드 `loose_entry`], 결정 액션 = `ENTER_SMALL`(사이저 각인 `capped_by="loose_first_tranche"` → `EntryDecider`) [코드] |
| 본 진입(leg 1) | 시나리오 트리거 도달(돌파 확인 또는 지지 리테스트) | 계획 1R 의 트랜치 가중 몫(§4-1, V1 사다리 판 초기 3:2:2:2 [U]; 사다리 V2 판은 본진입 없이 스타터 + 사다리 2 개를 2:1:1 로 — §4-1 '사다리 V2 판의 기하') — 본진입 뒤에도 사다리 2·3차는 유지, 전 트랜치 합계 1R | 터틀: 추가는 직전 **실제 체결가** 기준 [C] |
| 계획 2차(leg 2) | 사전 계획된 하위 구조 레벨(`structures_below`)에서 **resting LIMIT(계획가)**. 가격 DESCEND ∧ 수량 NON-INCREASING(q1≥q2≥q3), 전 트랜치 **단일 plan-level stop**, 총 리스크 1R 사전 고정 [코드 tranche_plan]. 갭이 계획가를 관통해도 무효선 X(없으면 손절선) 위면 leg 를 버리지 않고 계획가 지정가를 바로 내어 더 나은 가격에 체결하고, X 아래로 관통하면 체결을 발명하지 않고 폐기(정민님 X10 2026-10-13; plan_stop 이탈 = 미체결 leg 즉시 회수). [코드 계획 층 = leg2·3 이 `TrancheTrigger.PULLBACK_LIMIT`(resting LIMIT)로 선언됨 `tranche_plan`. **집행 층은 아직 가격 터치 후 MARKET** — `app/runtime/order_loop._submit_ladder_leg2`, STR-4 잔여] | 계획 안 | "계획된 사다리만 허용, 충동 물타기 금지" 원칙. 사전 계획 유무를 원장에 기록해야 Odean 처분효과와 구분 가능 [C] |
| 3차 | **MAX_TRANCHES=3** [코드]. 3차는 leg 2 와 같은 규약, 총 1R 불변 | | |

즉시 진입 판단은 **규칙**이지 재량이 아니다. 스타터 후 시나리오가 무효화되면 §4-1 EXIT_BY_AVG 로 청산한다(무효화 = X 확인 이탈·H 터치·이벤트, 2026-10-04 개정).

사다리 leg 좌표는 픽스가 아니라 **종목마다 구조·변동성 조건부**(대표님 지시). 현재 규칙(사다리 V2 판) = 1차는 X 이상 최근접 지지 중 스타터보다 0.75 ATR 이상 아래, 없으면 max(L0 − 1.0 ATR, X); 2차는 같은 규칙으로 1차 아래, 없으면 max(min(L0 − 2.0 ATR, 1차 − 0.75 ATR), X); X 아래 다리 없음 [코드 `rust/stock-strategy/src/swing_ladder.rs:80-98`, §4-1 '사다리 V2 판의 기하']. 아래는 V1 사다리 판·레거시 경로의 좌표다 [코드 `place_dynamic_ladder`]: leg1 = max(앵커 아래 최근접 구조 레벨, 앵커 − 0.5 ATR) · leg2 = max(2번째 구조 레벨, 앵커 − 1.0 ATR), 임펄스가 있으면 leg2 를 되돌림 59% 로 하향 클램프(Bulkowski n=1,956 중앙 되돌림, 실증) · 무효화 = 되돌림 67%(Bulkowski 2/3 생존, 62% 피보는 기각) · 분할 50/50(QuantifiedStrategies SPY 1993~ 승률 74→83%·PF 2.0→3.1, [S] 단일 실증 → env `TRANCHE_SPLIT` A/B). 구조 0개 ∧ 임펄스 없음이면 사다리 None(ATR 만으로 leg 날조 금지). 돌파 후보가 추격 강등으로 QUEUE 에 들어가면 M-5 리테스트 2-leg 사다리(leg1 돌파선·leg2 지지존 상단, `trig > hi > lo` 성립 시만) [코드].

### 5-3. 사이징 곱수 체인 (곱, 절벽 없음)

`qty = floor( 계좌자본 × risk% × final_mult / (entry − stop) )`, `final_mult = clamp(grade_mult × vol_mult × regime_mult × overheat_mult × rr_mult, 0.25, 2.0)` — **가동 5축 확정**(OWN-10 2026-09-20: 계좌 독립이라 정답지 v2 의 "시장 배분 밴드" 축은 정의 불가 → 삭제. 이체 API 가능 여부와 무관). 손실 제한 성격의 2축(누적 DD 감쇠·연패 감쇠)은 **폐지 확정**이라 체인에 없다(정답지 v2). [코드 `shared/quant/risk_sizer.final_size_multiplier` — 현행 8축(rr·dd 배선, market_band·loss_streak 는 None 중립): live `order_loop`·shadow `observe_loop` 진입 경로가 이 함수만 경유하고 분해가 진입 원장 `entry_meta.size_multiplier`·`EntryEvalRow.context_mults` 로 각인된다. **dd·streak·market_band 축 제거 = PLAN STR-22.** ACCUMULATE 트랜치 경로는 `portfolio/core_rebalance` 소관 미배선.] 그 뒤 참여율 1% ADV clip → notional 30% 캡(옛 Python 경로 20 % — Rust `plan.rs` `NOTIONAL_CAP_PPM`, §6) [코드]. [코드 현행에 남은 heat 6% 잔여 clip·Allocator drawdown throttle 은 손실 한도 폐지(§8)에 따라 제거 대상 → STR-22, heat 는 경고선]. ADV 결손 = NaN 스탬프·clip 미적용·1주 미만 = 무진입 [코드]. **곱수는 0 이 될 수 없다**(하드 차단은 §5-1 HARD_GATE 만).

- **결정 변경 2026-10-13 · 10-18**: 정민님 10-13 '곱수 감액·AND 조건 겹치기 금지'(STR-32 §0-1) — 플레이북 팩토리(V2) 패키지의 크기는 위 곱수 체인이 아니라 **위험 예산 × 카드 등급 한 칸**(A 1.25 · B 1.00 · C 0.75 · D 0.50 [U], `playbook::score` 등급 단계)이고 곱수는 기록만 한다. 10-18(FLOW §1-4): 위험 예산 = 셋업 유형 표(§4-1 결정 변경 ①) + **섹터 역할**(같은 틱 같은 섹터 경합에서 섹터 대비 3개월 상대강도 선도 ×1.0 · 추종 ×0.5 [U], 모르면 중립) [코드 `composition/plan/role.rs`] — 둘 다 패키지가 `SETUP_TYPE_RISK_TIERS_V1` 을 선언할 때만이고, **10-19 V6 회차의 12판이 모두 선언한다**(§4-1 결정 변경 ①) [코드 역할 `rust/stock-host/src/composition/plan/role.rs:23` `FOLLOWER_PPM` · 같은 틱 자본 순서 = 등급 → 역할 → 점수 → 키 `plan.rs:2163` `capital_order`]. 위 체인 문단은 V1 공장 패키지·레거시 경로의 기록이다.

## 6. 사이징·예산

| 규칙 | 값 | 근거 |
|---|---|---|
| 종목당 리스크(1R) | **현재 Rust 배포(V6 판)**: 진입 하나의 위험 = 셋업 유형 표 × 카드 등급 × 섹터 역할 **한 번 조회** — T-I 즉시 반응 1.5 % · T-II 지정가 단일 1.25 % · T-III 매집 사다리 1.0 %(등급 B 기준), 등급 A 1.25 · B 1.0 · C 0.75 · D 0.5, 섹터 선도 1.0 · 추종 0.5 [코드 `rust/stock-host/src/composition/plan.rs:583` `SetupType::base_ppm`·`:594` `RiskBudget`, `plan/role.rs:47`, `plan/impl/FLOW-1018.md` §1-4]. 아래는 그 전 판·플랫 예산(`NAV_RISK_0P5PCT_V1` = 50 bp, `plan.rs` `RISK_BUDGETS`)과 옛 Python 경로의 값이다: **0.5%** NAV 기본, 옛 Python 등급 배수 A 1.5 / B 1.0 / C 0.5 → 0.75 / 0.5 / 0.25% [코드 risk_sizer] (Rust 플랫 예산의 등급 단계는 A 1.25 · B 1.0 · C 0.75 · D 0.5). **단 사다리 프로필 쌍(§4-1, C3 국장)은 1R 대신 계획 손실 L = 4 % NAV**(정민님 2026-10-12: 3차까지 다 체결된 뒤 H 손절이면 한 종목 손실이 계좌의 4 %) — 등급·변동성·국면·과열·RR 곱수와 매크로 다이얼을 곱하지 않는다. 4 % 는 계획값이다: 갭으로 H 아래 체결되면 넘고, 1차만 체결된 채 H 면 ≈ 1.3 %. 종목 금액 상한 30 % 가 좁은 손절(< ≈ 22.5 %)에서 먼저 걸린다(집중 한도). **결정 변경 10-18 · 10-19**: V6 회차 판(12판)은 이 1R·L 대신 유형 표 × 등급 한 칸 × 섹터 역할(§5-3 결정 변경 항) — 위 값은 그 전 판과 그 판에서 연 lot(진입 핀)의 것 | 터틀 원저 0.5%(Whipsaw)~2%(기본) 범위의 하단 [C]. 5~10종목 집중·국내 소형주 상관 ≈ 1 이라 터틀 12시장 분산 전제보다 낮게 |
| 포지션 notional 캡 | **30%** 계좌자본, 전 종목(사다리 프로필 C3 30 % 와 같음) [코드 `NOTIONAL_CAP_PPM`]. 신규 진입·진입 사다리(1·2·3차 합계)·보유 중 개정 다리·흡수 반등 추가에 적용. **불타기(⑥.5·§7-1b·존 돌파/재시험 추가·보유 중 셋업 신호 추가 등 평단 위 추가)는 종목 30% 상한의 예외**(정민님 2026-10-21 "불타기는 예외 불타기는 30퍼 이상 보유 가능"), 현금·ADV 1%·실계좌 한도는 그대로 [코드 `manage.rs` `AddCap`] | 정민님 2026-10-13 "전 종목 30%로 해"(이전 20 %) |
| 참여율 | 주문 notional ≤ ADV × 1.0%(초과분 수량 축소) [코드 ADV = 20세션 통합·하루 전체 공식 거래대금(없으면 종가×거래량), 통화 단위 — 2026-10-05 US 단위 결함(10⁴ 배) 수정] | 시장충격 [C] |
| 포트 총 오픈 리스크(heat) | 6% 계좌자본 = **경고선**(차단·Allocator 축소 폐지, 정답지 v2). 대시보드 상시·일일 보고·주간 회고에 표시 [코드 현행 = A13 차단 + Allocator throttle → PLAN STR-22] | Elder 6% 월 손실 규칙과 같은 자릿수 [S] |
| 상관 클러스터 | 60~120일 상관 ρ≈0.7 클러스터별 노출 25% = **표시·회고 의제 경고선**(상한·차단·곱수 아님, §8) | KP 설계 [S] → 집계 배선은 MEA-14 |
| 변동성 곱수 | `vol_mult = clamp(목표 / 기준 지수 실현 연변동성, 1.0, 1.5)` — 목표 = 기준 지수(KR KOSPI · US 섹터별 SPY/QQQ — 기술·통신 QQQ, 나머지 SPY)의 장기 중앙값(대표님 2026-10-06; 표 `python/stockbot_io/universe/regime_basis.v1.json` — SPY 12.4 % · QQQ 16.2 % 측정, 측정 전 = null → NOT_READY 1.0, 기본값 없음); **하한 1.0: 변동성이 크다고 비중을 줄이지 않는다**(대표님 2026-10-05 "변동성 큰 곳은 좋은 자리 들어가서 크게 먹을 기회"; 손절 거리가 이미 1R 수량을 정한다), 낮은 변동성만 최대 1.5배 [코드 `stock_data::quant::risk_sizer::SizeMultParams::vol_mult_lo` 1.0]. 추가 정교화는 안 함 — 30년·50시장·2,750트레이드에서 정적 대비 위험조정수익 유의차 없음 [S] | 사이징 방식 최적화는 기대값 낮음 |
| 초기 stop 거리(tier ATR 폴백) **[2026-10-04 개정 → §4-1: 손절 = 무효화선 X(종가 확인) + 하드 손절 H = X − 패키지 쿠션. 아래 0.4 ATR·tier 폴백은 폐기 대상(구조 없으면 시나리오 미생성). 2026-10-22 개정: 1.0 ATR 은 사이저의 바닥이 아니라 신규 계획 H 의 바닥으로 되살아났다 — H = min(X − 쿠션, E − 1.0 × 일봉 ATR), 쿠션 현 V2 판 0.25 ATR (§4-1 하드 손절 H 행; `swing_ladder.rs` `initial_stop`)]** | mega 1.0 · large 1.2 · mid 1.5 · small 2.0 · micro 2.5 · unknown 2.0 ATR [코드]. 구조 stop 있으면 구조 − **0.4 ATR**, 최소 1.0 ATR floor [코드 사이저]. **§7-1 은 구조 하단 − 0.5 ATR 버퍼** — 두 값이 다른 코드 경로(사이저 vs 포지션 관리)인지 같은 값의 드리프트인지 코드 대조 후 하나로(MEA-12, 아스트라 ③) | 소형주일수록 넓은 stop = 작은 수량 |
| stop 폭 상한 | SWING 8% [코드 `plan.rs:786` `MAX_STOP_WIDTH_BP` — 패키지 모델·사다리 프로필이 없는 초안의 기본]. **2026-10-04: 기준 = 앵커 − H, 상한은 패키지 선언(초기값 8%), §4-1**. **현재 값: 사다리 V2 판 20 %(FIX-1025 C6(d)), 사다리 프로필 쌍 30 %, 거기에 주봉 ATR 1.5 배 한도(§4-1 '사다리 V2 판의 X'), 돌파 계열 X 가 돌파 구조 안이면 max(패키지 상한, 12 %)**. 넘으면 REJECT(STOP_TOO_WIDE) — R 임계 미달 셋업은 버린다. **2026-11-03 개정**: 무효화 모델 판본(패키지 상한·프로필 상한·돌파 12 %·주봉 1.5 배)은 거부하지 않고 기록(`stop_over_cap`·`stop_beyond_weekly`), 수량은 1R ÷ 주당 위험뿐 — 8 % 기본(`MAX_STOP_WIDTH_BP`)은 그대로 거부 | 오닐·미너비니 −7~8% [S] |
| Kelly | 채택 안 함. 승률·페이오프 추정 오차에 극도로 민감, 파산확률 1차 출처 미확보 [U] | 엣지 측정(§11) 후 재검토 |
| ACCUMULATE 비중 | **폐지**(2026-10-06, §7-2) — 오래 들고 가는 포지션도 1R 사이징·같은 손절선. [코드 `core_rebalance` 경로는 폐지 대상] | 대표님 "장투엔 비중 크게 두고싶지 않다" |
| 스타터 | 계획 1R 의 1/3 (V1 사다리 판). 사다리 V2 판은 첫 트랜치 = 가중 2:1:1 의 절반(다리 하나면 3/4, 다리 없으면 계획 전량 — `swing_ladder.rs:94-95`) | §5-2 |
| 2·3차 예약금 | 계획 사다리 leg2·3 = `CONDITIONAL_CLAIM`(우선권), 주문 제출 직전 `HARD_RESERVED` 로 승격. **2026-10-22 정민님: 받쳐진(funded) 로트의 조건부 청구권은 새 진입·불타기 가용 현금에서 뺀다**(§4 '계획 금액 전체 예약') — 가용현금 = 계좌 현금 − hard_reserved − 받쳐진 계획 금액. leg 폐기·무효화 시 즉시 FREE | 정답지 v2 · §1 자본 수명 |
| 위험 예산 결정 변경(2026-10-13 · 10-18 · 10-19) | §5-3 결정 변경 항 · §4-1 결정 변경 ① — 유형 표 × 등급 한 칸 × 섹터 역할, 10-19 V6 회차의 12판이 선언(그 전 판 = 위 1R 0.5 % · 사다리 프로필 L 4 %, 그 판의 열린 lot 은 진입 핀) | 정민님 10-13 03:2x · 10-18 #4′ · T1.9(10-19) |
| Scenario 위험 제출(Risk Geometry) [목표] | 시나리오는 자본 요청에 `planned_loss_at_invalidation · gap_loss_estimate · liquidity_exit_cost · event_tail_exposure · time_at_risk · conditional_additional_capital` 을 싣는다 — 차단값이 아니라 **배분 입력 + 대시보드 노출**(§8 "막지 않되 숨기지 않는다") | GPT 2차 감사 §9 |

## 7. 포지션 관리 — 보유 시간 없음, 차트 구조로 손절선을 올린다 (대표님 2026-10-06)

**대표님 원문(2026-10-06)**: "진입하고나서 홀딩 시간개념자체를 버려 … 좋으면 계속 들고가는거고 안좋으면 진입안하고 무효화되면 손절하고 … 장투도 하나의 포지션관리중 하나야" · "단타~단기 스윙하면서 장투는 포지션관리하면서 오래 끌고갈수도 있는거고 … 단타로 들어가도 괜찮으면 본절올리면서 좀 더 홀딩하는거고 먹을건 먹을수있게 본절 올리던가 해서 차트 구조에 맞게". 결정 기록 = `docs/research/2026-10-06-owner-decision-no-holding-time.md`.

**원칙**
- **보유 시간으로 청산하지 않는다.** 보유 상한·time-stop·재평가 기한 없음. 장중(단타 성격)으로 들어갔든 스윙 자리에서 들어갔든 진입 방식이 보유 기간을 정하지 않는다 — 장중 진입도 좋으면 들고 가고, 당일 강제 청산은 없다.
- **청산은 세 가지뿐**: ① 손절선 터치(H 또는 아래 사다리로 올라간 손절선) ② 무효화 확인(X 종가 이탈 → §4-1 EXIT_BY_AVG) ③ 사건(⑤ block 공시). 손절선이 평단 위에 있으면 ①이 곧 익절이다.
- **고정 익절(분할 매도) 없음.** 수익은 손절선을 구조에 맞춰 올려서 지킨다. 좋으면 불타기한다. **결정 변경 2026-10-18**(정민님 '익절·관리 = 셋업 × 종목 등급별 두 프로필 + 강한 저항대 판단'): 플레이북 lot 에도 고정 비율 익절·보유 시간 익절은 여전히 없지만, **TP1**(스윙 = 절반의 손절선 guard · 단타 = 로트 전체 손절을 TP1 선으로)과 **강한 띠 판단**(거부 = 전량 익절 · 스윙 애매 = 절반 · 단타 급등 = 3분의 1)이 익절을 낸다 — §7-1 보정. V4 lot 은 이 줄 그대로.
- **장투는 별도 전략이 아니라 이 관리의 결과다.** 추세가 높은 저점을 계속 만들면 손절선이 안 걸려 오래 들고 간다. 별도 지평 태그·승격·목표비중·재평가 일정이 없다(§7-2).
- 근거(관리 시뮬레이션, 국장 일봉 2011~2026, 같은 진입에서 관리만 바꿈 — `docs/research/2026-10-06-acc-factor-search/README.md`): 거래당 순 R 학습/봉인 = 현행(TP1·TP2·time-stop·60일·0.75R 본절·R 배수 불타기) +0.11/−0.06 · 구조 관리(아래 사다리, 1.5R 폴백 본절) **+0.44/+0.19**(진입 집합 `near_high+vol_contract+turnover_surge`), 다른 두 진입 집합에서도 구조 관리가 현행보다 학습·봉인 모두 높다. 보유 거래일은 결과로 중앙값 7~12·상위 10% 33~40. 구조 관리 안은 현행·시간 없는 R 배수 안을 본 뒤 추가한 사후 비교라 Shadow 에서 다시 잰다 [U].

### 7-1. 손절선 사다리 (구조 · 올리기만)

용어: **확정 저점** = 완료봉 저가가 앞 2봉·뒤 2봉 저가보다 낮은 봉(뒤 2봉이 닫힐 때 확정, 미완료봉 금지). **높은 저점(HL)** = 직전 확정 저점보다 높은 확정 저점. 쿠션 = 0.3 × ATR14(그날 판정 시점에 닫힌 봉 기준) [U]. 손절선 = 포지션 공통 하나, `raise_only`.

| 단계 | 들어가는 조건 | 손절선 | 트레이더 의도 |
|---|---|---|---|
| 0 진입 | 체결 | H = X − 쿠션(§4-1). X 위 하락 = 정상 눌림(사다리 2·3차 자리) | 진입 근거(구조)가 깨질 때만 나간다. 넓게 잡고 그 안에서 3차까지 |
| 1 장중 본절 (단타 구간) [U] | 진입 세션 ~ 첫 일봉 HL 전: **H1 확정 저점이 평단 + 왕복비용 위**에서 생김 | max(현재, 평단 + 왕복비용) — 장중 구조로는 **본절까지만** 올린다 | 단타로 들어가 바로 가는 종목은 손실 가능성을 지우고 들고 간다. 장중 저점에 바짝 붙여 일봉 추세를 털리지 않게 본절 위로는 안 올린다 |
| 1′ 폴백 본절 | MFE ≥ **1.5R** [U](일봉 HL 유무와 무관 — 시뮬 C2 와 같은 정의. 본절 = 평단 + 왕복비용 30bp [U] — KR 값, US 왕복 약 0.6 % 는 시장별 키가 생기기 전까지 30bp 로 낮게 잡힘) | max(현재, 평단 + 왕복비용) | 구조가 늦게 생기는 급등에서도 먹은 걸 지킨다(0.75R 고정 본절은 폐지 — 시뮬에서 본절 청산 30~37% 로 너무 일찍 털림) |
| 2 구조 트레일 (추세 보유) | **일봉 HL 확정** | max(현재, HL − 쿠션) | 저점이 높아지는 동안 계속 보유. 손절선은 눌림이 끝난 자리 아래에만 둔다 |
| 2′ 낮은 저점 | 직전 확정 저점보다 낮은 확정 저점(LL) | 변경 없음 | 추세 훼손 **경고**(SCENARIO_WEAKENED·집중관찰). 청산은 손절선·X 가 한다 |
| 3 과열 조임 [U, 켬 — 플레이북 스윙 lot, TP1 뒤] | 종가 > EMA20 + 3 ATR 또는 장대양봉 3연속(완료 D1 3봉 모두 범위 ≥ 1.5 ATR ∧ 종가가 범위 상단 25 % 안) | max(현재, 직전 일봉 저가 또는 장중 확정 저점 − 쿠션) | 클라이맥스 반납 줄이기 — 리드 10-18(G-8 '기본 ON', 패키지 스위치 없음) · 정민님 10-18 프로필: 스윙 프로필의 일봉 과열 조임(단타는 장중 급등 조임 — 본절 뒤 3분의 1 익절 + 15분봉 트레일 시작). 측정은 반사실 '안 조였다면' [코드 pm 행 `b6_heat`(pm.toml:195)] |

- 돌파 플레이북(S04)은 **돌파 레벨 리테스트 지지**(리테스트 저가 위 종가 마감)도 단계 2와 같은 확정 저점으로 본다.
- 판단 시점: 일봉 단계 = **완료된 일봉만** 읽는다 — 오늘 종가로 확정된 높은 저점은 다음 세션 첫 판정 봉(KR 09:15 M15 마감)에 손절선으로 올라간다(형성 중인 봉을 확정 봉으로 쓰지 않기 위해). 대가: 그 사이 밤에 새 손절선 아래·옛 손절선 위로 갭이 나면 옛(낮은) 손절선이 잡는다. H1 단계 = 닫힌 H1 봉. 장중 손절선 **터치**는 체결 틱으로 즉시 감시(보호 청산은 kill 밖, §8).
- 손절선이 평단 위로 올라간 뒤의 터치 청산 = 익절(EXIT_BY_AVG 평단 이상 분기와 같은 기록).
- **보정 10-18 — 플레이북 lot 의 관리 = 단타·스윙 두 프로필**(정민님 2026-10-18 '익절·관리 = 셋업 × 종목 등급별 두 프로필 + 강한 저항대 판단'; 설계·구현 = `plan/impl/FLOW-1018.md` §1-7 '구현 10-18 — 프로필', 위 사다리는 V4 lot 의 것): 셋업 계열 × 종목 등급(스토리 점수 S·A·B·C, 등급 없음 = 스윙)으로 프로필을 정함. 단타 = 빠른 본절(장중 확정 저점 ≥ 평단 + 비용, 장중 급등 2 ATR) · TP1 에서 로트 전체 손절을 TP1 − 0.3·ATR · 그 뒤 15분봉 확정 저점 트레일 · 급등 3분의 1 익절 · 불타기 없음. 스윙 = 지지 확인 본절만 · TP1 guard(절반) · TP1·진짜 본절 뒤 일봉 높은 저점 − 0.3 ATR 트레일 · 일봉 과열 조임(단계 3) · 불타기 가드. 두 프로필 모두 TP1·TP2 포함 위의 강한 띠(강도 ≥ 4.159)를 완료봉으로 판단(돌파 = 띠 위 종가 + 실측 CVD 또는 거래량 · 거부 = 띠 아래 복귀 또는 긴 윗꼬리 + CVD 약화 또는 거래량 감소 · 애매): 단타 거부 = 전량 익절, 스윙 돌파 = 손절을 띠 바로 아래로 · 거부 = 전량 익절 + 재매수 대기 5거래일 · 애매 = 절반 익절. TP2 자동 절반 매도 없음. 이 보정 아래의 '고정 익절(분할 매도) 없음'은 '보유 시간·고정 비율 익절 없음'으로 읽는다 — 익절은 강한 띠의 판단·TP1 선·트레일이 낸다(§7 원칙·§7-1d 문구 = 10-18 T1.10 에서 정리). [코드 프로필 `rust/stock-strategy/src/playbook/profile.rs:474` `TradeProfile` · 급등 2 ATR · 3분의 1 `profile.rs:93`·`:96` · 스윙 트레일 쿠션 `:126` · 긴 윗꼬리 · 거래량 앞 20봉 · 최소 5봉 `:130`·`:133`·`:137` · CVD 는 매수·매도 주도 체결이 봉 거래량의 50 % 이상을 덮을 때만 실측으로 읽고 아니면 거래량으로 확인 `:141` · 재매수 대기 5거래일 `:144` · 띠 판정(돌파 · 거부 · 애매) `profile.rs:709` `judge_band` · 띠 강도 문턱 `rust/stock-host/src/composition/manage.rs:7373` · TP1 선 = TP1 − 0.3·D `rust/stock-strategy/src/playbook/tp1.rs:43` · 리듀서 guard `rust/stock-position/src/event.rs:404`·`:418` · exit 행 `x3g`(guard 손절 매도) · `x11`·`x11r`(띠 거부 전량 — `x11r` = 거부로 정한 상태에서 다시 판다) · `x12`(애매 절반) · `x13`(급등 3분의 1) · PM_RULE `rust/stock-strategy/src/playbook/pm.rs:107` playbook-pm.2026-10-19.1]. **사람의 취소**(리드 결정 10-18, 2026-10-19 보강): 사람이 시스템 익절 매도(TP1 선 · 띠 거부 · 애매 절반 · 급등 3분의 1)나 악재 1/3 축소(10-19)를 취소하면 그 세션 동안 그 매도들을 다시 내지 않는다 — 손절·보호 매도는 그대로, 다음 세션 다시 판단 [코드 `rust/stock-host/src/composition/manage/profile.rs:189` `person_holds` · exit 행 조건 `NOT person_take_profit_held`]. 증권사(HTS)에서 직접 한 취소는 취소 사실만으로 판단한다 — 런타임이 요청하지 않은 세션 완료 전 취소 = 사람의 취소, 프로필 메모리 유무와 무관(10-19) [코드 `manage.rs:10515` `broker_side_cancel`]; 세션 보류를 적어 둘 프로필 메모리가 없는 lot 은 `PM_PERSON_CANCELLED_SALE` 기록만 남기고 그 몫을 다시 내지 않는다 [코드 `manage.rs:10556`].
- **보정 10-18 — 플레이북 lot 의 본절**(FLOW §1-6): 위 단계 1(장중 본절)·1′(MFE 1.5R 폴백 본절)은 V4 lot 의 것이다. 플레이북 lot 은 'MFE 1R → 본절'을 지우고 **지지 확인 본절**(진입 뒤 지킬 존을 M5 종가가 되찾으면 손절을 존 하단 − 쿠션으로 올린다 — 그 값이 평단 + 시장 왕복 비용(KR 30 · US 60 bp, 2026-10-19 — 그 전 = 패키지 키 30 bp 하나) 이상이면 진짜 본절 `b1s_true`, 아래면 구조 올림 `b1s_struct`; 되찾기 전에 존 아래 M5 종가면 그 존은 실패로 은퇴 `b1f`) [코드 pm 행 `b1s_true`·`b1s_struct`·`b1f`(pm.toml:90·98·109) · 비용 `rust/stock-strategy/src/playbook/pm.rs:116` `round_trip_cost_bps` · 지킬 존 `rust/stock-host/src/composition/manage.rs:7586` `observe_protected_zone` · M5 되찾기 `rust/stock-features/src/families/zone.rs:196`]을 쓰며, EMA21 전환·15분봉 트레일은 진짜 본절 뒤에 시작한다(PB-MOM 제외). 단타 프로필은 여기에 빠른 본절(장중 확정 저점 ≥ 평단 + 비용, 급등 2 ATR)을 더한다(위 보정).

### 7-1b. 불타기 — 추세 중 눌림 저점이 확인될 때 (정민님 O16 2026-10-25)

정민님 2026-10-25 05시: "불타기는 추세 파악하고 끝에서 불타는게 아니라 추세 유지될 거 같고 약간 눌림이 발생했고 그 눌림이 저점 같을 때 확인되면 불타기 … 최대한 수익금 반납하지 않도록". `SWING_INVALIDATION_LADDER_V2` 다리 핀 패키지(FIX-1025 C6(d) 새 버전)의 불타기는 아래 하나다(pm 행 `b5_pb`). 그 핀이 없는 이전 버전(보유 lot 포함)은 진입 때 고정된 의미 그대로 아래 'V1 핀' 표를 따른다.

| 규칙 | 값 | 트레이더 의도 |
|---|---|---|
| 추세 유지 | 일봉 EMA20 > EMA50 이고 마지막 확정 일봉 종가 > EMA50 | 추세의 끝이 아니라 이어지는 중에만 키운다 |
| 눌림 | 직전 추가(없으면 첫 체결) 뒤 확정 일봉의 최고 고가에서, 그 뒤 최저 저가까지 일봉 ATR14 × 0.75 이상 되돌림 | '약간의 눌림'을 숫자로 — 변동성에 맞춘 깊이 |
| 눌림 저점 확인 | 최신 확정 일봉에서 한 번: 저점 뒤 첫 양봉(종가 > 시가)이 직전 봉 고가 위 마감, 또는 저점 봉 자체가 진입선 `E`·돌파 기준선·EMA20 을 찍고 그 위로 마감한 아래꼬리 반등 양봉(아래꼬리 ≥ 봉 범위의 절반) | 저점이 잡힌 걸 본 뒤에 산다 — 떨어지는 칼 아님 |
| 손절선 | 추가와 함께 max(현재 손절, 눌림 저점 − ⌊일봉 ATR × 0.25⌋)(호가 단위 아래로) — 올리기만, 같은 봉에서 추가 판단은 올린 손절로 다시 한다 | 눌림 저점이 깨지면 나온다 |
| 수익 반납 방지 | 그 손절에서 전체 lot 이 손실이 아니어야 함 — 새 평단 ≤ 손절(평단 상한 `average_cap`). 그래서 손절 ≥ 평단(이익 중)이 함께 성립 | 추가해도 지금까지의 이익을 잠근 채 키운다 |
| 크기 | 그 조건을 만족하는 최대 수량, 직전 다리(첫 추가 = 추가 전 보유 전량) × `pyramid_size_ratio` 이하 — 0.5(`SWING_PM_V4` 문법 상한 = 리듀서의 '직전 다리 절반' 불변식) | 조건이 허락하는 만큼 크게, 직전 다리의 절반까지 |
| 횟수 · 그 밖 | 플레이북 변형의 최대 3회 · KR 상한가 5 % 이내 아님 · 스윙 프로필만(단타 = 불타기 없음) · 사람 lot 아님 | — |
| 없앤 조건 | TP1 뒤 · 직전 고점 돌파 · 과열 · 손절 위 여유 1 ATR · 거래량 | "끝에서 불타는 게 아님" — 돌파 추격·TP1 대기를 뺀다 |

[코드 pm 행 `b5_pb`(`strategies/judge/pm.toml`, pm.2026-10-25.2) · 존 추가 `a2b`·`a2r` 와 `b5_pull`·`b5_held_brk`·`b5_mom`·`b5_brk` 는 `pyramid_rule_v1` 로 V1 핀 lot 만 · 피처 `pullback_low_d1`·`pullback_low_confirmed`·`ema50_d1`(`rust/stock-features/src/families/held.rs` `d1_pullback`, 깊이 `PULLBACK_DEPTH_ATR_PPM`) · 손절 레벨 `pyramid_pullback_stop`(`rust/stock-host/src/composition/manage/judge/levels.rs`, `PYRAMID_PULLBACK_STOP_ATR_PPM` `rust/stock-strategy/src/playbook/pm.rs`) · 평단 상한 검사 `pullback_stop_keeps_average`·`pullback_add_sized`(`manage/judge/lot.rs`) · 눌림 기준 시각 = `ManageMemory::last_add_ns`(추가가 나간 시각) 없으면 첫 체결 · 기록 `PM_ADD_PULLBACK_LOW`·`PM_PYRAMID_PULLBACK_STOP`·거절 `pyramid_trend_broken`]

**V1 핀(이전 버전 패키지)의 불타기** — 진입 때 고정된 의미, 바꾸지 않는다:

| 규칙 | 값 | 트레이더 의도 |
|---|---|---|
| 조건 (전부 AND) | ① 손절선 ≥ 평단(포지션이 이미 손실 없는 상태) ② 진입·직전 추가 뒤 **새 HL 확정** ③ 그 뒤 **직전 스윙 고점 돌파 종가**(또는 S04 돌파 레벨 리테스트 지지 확인) ④ 추가 횟수 < 패키지 상한(≤ 3) ⑤ 과열 아님(종가 ≤ EMA20 + 3 ATR) ∧ 상한가 5% 이내 아님 ∧ 상방 VI 직후 60초 아님 ⑥ 시나리오 약화·warn 공시 없음 | 이익 난 포지션에만, 눌림-재돌파로 추세가 다시 확인된 자리에서 키운다. 손실 중 추가는 구조적으로 불가 |
| 크기 | 직전 leg × 0.5(패키지 키 `pyramid_size_ratio`) | 위로 갈수록 작게 — 평단을 덜 끌어올린다 |
| 종목 금액 상한 | 불타기(⑥.5·§7-1b·존 돌파 추가 등 평단 위 추가)는 종목 30% 상한의 예외(정민님 2026-10-21), 현금·ADV 1%·실계좌 한도는 그대로. 흡수 반등 추가(평단 아래일 수 있음)·개정 다리는 30% 유지 [코드 `manage.rs` `AddCap`] | 이익 난 종목은 30% 를 넘겨 키운다 |
| 손절선 | 추가 직후 max(현재, 새 HL − 쿠션). 추가 뒤 **(평단 − 손절선) × 전체 수량 ≤ 최초 1R**, 넘으면 추가 수량을 줄인다(1주 미만이면 추가 안 함) | 키워도 최초 위험 1R 을 넘지 않는다 |
| 사다리 회수 | 첫 불타기 전에 미체결 사다리 leg(2·3차)를 전량 회수 [코드 배선됨] | 하단 물타기 잔량과 상단 불타기가 동시에 위험을 늘리지 않게 |
| 폐지 | MFE ≥ 1.0R arm·R 레벨마다 추가(가격만 보고 키움) · conviction 1.2 게이트(과거 자료로 검증 불가, 생산자 재확인 전 미사용) | 시뮬 구조 안이 R 배수 안보다 높음 |

- **결정 변경 2026-10-18**(FLOW §1-7 불타기 가드 · 프로필): 플레이북 lot 의 불타기는 위 조건에 더해 TP1 뒤(guard 또는 waived) · 직전 추가·TP1 뒤 눌림 · 과열 아님 · 상한가 근처 아님 · 손절선 위 여유 · 추가 뒤에도 평단이 손절선 아래(이익이 잠긴 채) [코드 zone.add `a2b`·`a2r` · pm 행 `b5_*`(pm.toml)], 그리고 **스윙 프로필만**(단타 = 불타기 없음). **보유 중 셋업 신호**(FLOW §1-8, 10-18): 그 종목의 `STRUCTURE.SETUPS` 돌파 계열 쌍이 lot 의 선 위에서 발화하면 눌림-재돌파의 확인으로 읽고 같은 불타기 가드로 추가한다 — 두 번째 진입은 gate 행 `g12a`(INSTRUMENT_HELD)로 그대로 거부, 판정일마다 `PM_SETUP_SIGNAL_HELD` 기록, 지지 계열 셋업은 지킬 존 후보 [코드 pm 행 `b5_held_brk`(pm.toml:235) · `rust/stock-host/src/composition/manage.rs:7324`]. 사람 lot 에는 시스템이 위험을 더하지 않는다. 악재 1/3 축소 뒤 흡수 반등 추가(`b7_absorb`, §7-1c 결정 변경 — pm.toml:252, 리듀서 `AbsorbAddRequested` `rust/stock-position/src/event.rs:348`)만 손절선 ≥ 평단을 요구하지 않는 예외다.

### 7-1c. 유지하는 규칙

| 규칙 | 값 |
|---|---|
| stop 불변식 | **올릴 수만 있다**(`raise_only`), `current_stop < initial_stop` 은 PositionError [코드]. 손실 회피 목적 SL 확대 금지 |
| 무효화 | §4-1 X 확인 이탈 → EXIT_BY_AVG · H 장중 터치 → 보호 청산 · 사건 → ⑤ |
| 조기청산 | ① 선제손절(X 집중관찰 구간 안에서만, §4-1) · ③ 종가확정 이탈(= X 확인) · ⑤ 악재공시 즉시 전량청산(DART 화이트리스트 block 5종 = 감사거절·횡령·상폐·부도·거래정지 — 합병·주식교환·주식이전·공개매수로 인한 상폐·거래정지는 원인 표지로 가른다(리드 08 10-14): 현금으로 정리되는 상폐(현금 합병·공개매수) `delisting_merger` = 같은 청산·신규 금지, 악재 집계에서 분리 / 다른 주식으로 바뀌는 상폐(주식교환·주식이전·주식 합병·지주사 합병) `corporate_action_unfollowed` = 신규 금지 + 불타기 동결, **자동 청산 없음**, 보유를 데스크에 띄워 정민님 판단 / 합병 심사 중 매매정지 `merger_halt` = 신규 금지만, **현금 대가가 정해진 피인수 쪽 — DS005 회사합병결정·주식교환이전결정의 글(소멸회사·완전자회사 = 이 회사, 1주당 현금·교부금 하나, 주식 비율 없음) 또는 공개매수신고서(대상 회사 = 이 회사, 공개매수 가격 하나) — `cash_merger_pending` = 신규 금지(나이 무관), 같은 종류의 철회·결과보고서·종료보고서·상장폐지가 나오면 풀림, 판단 못 하면 표지 없이 사유만 (리드 11-04 O-30e)**, warn = 감자·유증 → 불타기 동결, 폴 300초, assessment 없음 = 발동 안 함; **US = SEC 8-K Item 같은 규칙**(정민님 D5 2026-10-14, 아래 표 — 단 US 현금 합병 **종결**(2.01 + 주당 현금 대가) 상폐는 청산 없음 `corporate_action_cash_out`, 리드 11-04 O-30)) · ⑥ 부분 손절(M-9) **기본 OFF**. ③.42 역신호는 현행 유지(측정 대상) |
| 물타기 | **계획 사다리(§5-2 leg 2/3) 외 금지**. 사후 판단 추가매수 0 [C Odean] |
| attended 게이트 | 실자본 첫 ADD·첫 news 청산은 사람이 지켜보는 관측 후 무인 전환 |
| 세션 창 | 관리 09:00~15:40 KST / US REGULAR. 장외 합성 청산 금지 |
| 악재 축소(2026-10-18) | **결정 변경**(정민님 10-18 #5, FLOW §1-5): ⑤ 존속 위협형 공시는 그대로 전량, **그 밖의 악재 공시(감자 · 불성실공시 · 유증 · CB/BW, US 8-K 3.02 · 3.03) = 1/3 축소** — 공시 하나에 한 번, ⌊q/3⌋ MARKET, 보호 사슬 밖(exit `x1r`), 0주면 기록만. 위 '⑥ 부분 손절 기본 OFF' 와 'warn = 불타기 동결'은 그대로 두고 이것이 더해진다. 축소한 lot 의 흡수 반등 추가 = pm `b7_absorb`(F4 확인 · 처음 1R 안 · 공시당 한 번 · 추가가 > 손절선, 스윙 프로필) [코드 exit 행 `x1r`(exit.toml:233) · `rust/stock-host/src/composition/manage/judge/disclosure.rs:213` `reduce_third` · pm 행 `b7_absorb`(pm.toml:252)]. **2026-10-19**: 사람이 그 축소 매도를 취소하면(그의 `ORDER_CANCEL` 또는 증권사 직접 취소) 그 공시 몫은 다시 내지 않고 그 세션의 다른 축소·익절 매도도 보류한다(`x1r` 에 `NOT person_take_profit_held`, exit.2026-10-19.1). 사람의 취소가 아닌데 한 주도 못 팔고 끝나면(거절 · 사전검사 거부 · 체결 0 취소) 그 공시를 '안 다듬은' 것으로 되돌리고 원인별 대기 뒤 다시 묻는다 — 판 수 = max(리듀서 기록, 사실), 보호 매도를 위한 선취소는 되돌리지 않음 [코드 `manage.rs:10445` `restore_part` · `:8967` `exit_back_off` · gate 행 `g18`(gate.toml:805)] |
| US 관리 | 같은 격자. 계획 target 도달 전량청산·보유 세션 수 time-stop 은 이 원칙으로 폐지(대표님 원문은 국장 — 원칙에 시장 구분이 없다고 본 해석, 확인 대상). **피라미딩(불타기) = KR 과 같은 규칙으로 켬**(정민님 2026-10-21 "미장 불타기 켜라" — 이전: 플레이북 lot 만, SB-75): US 는 VI 없음(`NotApplicable` 통과)·US `REGULAR` 세션 마감 1분 전까지·US 호가 단위 [코드 `manage/judge/bar.rs` `pyramid_on`] |

### 7-1d. 폐지 (2026-10-06)

TP1(+1R 분할 매도)·TP2(+3R 잔량 분할 매도)(**결정 변경 2026-10-18**: V4 lot 기준 — 플레이북 lot 은 TP1 을 다시 쓴다: 분할 매도가 아니라 스윙 = 절반의 손절선 guard · 단타 = 로트 전체 손절을 TP1 선으로, TP2 = 그림·기록만·자동 매도 없음; §7-1 보정) · time-stop(5봉 정체 ∧ MFE < 0.5R) · 보유 상한(SWING 60거래일) · 0.75R 고정 본절 · R 배수 불타기 arm · chandelier 트레일(고점 − k ATR, MFE ≥ 2R 개시) · giveback(MFE ≥ 1R 후 40% 반납 청산 — 구조 트레일로 대체, 시뮬 구조 안에 없음) · 당일 청산 3경우 중 "목표 도달". 분기 우선순위 = ①EXITED ②데이터 불량→HOLD ③손절선 터치 → FULL_EXIT(EXIT_BY_AVG 기록) ④X 확인 이탈 ⑤사건 ⑥손절선 갱신(1·1′·2·3) ⑦불타기 ⑧재시나리오.

[코드 2026-10-06 = 새 관리 문법 `SWING_PM_V4` + 청산 순서 `STRUCTURE_LADDER_V1` + 패키지 `S04_SWING_BREAKOUT@1.4.0`(PLAN STR-28): 단계 0·1·1′·2 와 §7-1b 구조 불타기 구현, 단계 3 과열 조임은 미구현(기본 끔과 같음) — 10-18: 플레이북 lot 에 구현(pm `b6_heat`, 스윙 프로필 · TP1 뒤, 위 §7-1 보정). 확정 저점 = `stock_data::structure::market_structure::fractal_pivots`(좌우 2봉, 완료봉), D1 ATR14 = 닫힌 일봉 Wilder. 불타기 후 리듀서 검사 = "새 손절선 < 추가 매수가"(손절선 ≥ 새 평단 허용 — 위험 0 이하). 1.0.0~1.3.0 lot 은 진입 시점 핀(구 격자) 그대로. 미구현: 손절선이 평단 위일 때 터치를 익절로 따로 기록하는 귀속(현재 보호 청산으로 기록), 반사실(counterfactual) 경로의 구조 사실(현재 ③·③.42·1′ 만).]

### 7-2. 장투 = 관리의 결과 (ACCUMULATE 경로 폐지)

- 별도 진입 경로·지평 태그·SWING → ACCUMULATE 승격·목표비중·12분할·90일/12개월 재평가 없음. 오래 들고 가는 종목도 같은 1R 사이징·같은 손절선 사다리로 관리한다(대표님: 장투 비중을 크게 두지 않는다).
- `ACC_HIDDEN_GEM` 패키지는 Shadow 에서 뺀다(대표님 2026-10-06). 꿀종목 4조건(§3-2)은 신규 진입 조건으로 쓰지 않는다 — 대체 = §3-2a 선정 품질 축(차트 핵심 + 재무 거르개, 대표님 승인 2026-10-07, 가중 0 관측부터).
- 논지형 청산(⑤ block 공시)은 모든 포지션에 그대로 적용된다.

## 8. 리스크·서킷 (차단 vs 표시)

**정답지 v2 정본(대표님 2026-09-19 확정)**: 손실 제한 장치 5종(일손실·누적 DD·총위험·연패·상관)은 **전부 차단·감쇠에서 표시·경고로 강등** — 진입 설계(§4·§5)가 리스크를 관리한다. 차단은 §5-1 HARD_GATE(정합성 6종 + 운영 안전)만. [코드 현행은 아래 각 행의 `[코드]` 대로 차단·감쇠가 남아 있다 → PLAN STR-22]

| 장치 | 동작(정본) | 코드 현행 · 근거 |
|---|---|---|
| 일손실 | 당일 실현+평가 손실을 대시보드·일일 보고에 표시. **기준선·진입 정지·auto-kill 없음(폐지)**. 회고 항목 자동 생성은 유지 | [코드 = 2.0% 초과 시 신규 진입 정지 + live `AUTO_KILL_ON_BREACH` 자동 트립·다음 KR 거래일 09:00 자동 해제(`order_loop`·`kill_switch`) → 정지·트립 경로 제거] · 대표님 "손실 제한 장치 폐지" |
| 누적 DD | 고점 대비 손실을 대시보드·주간 회고에 표시 + 다음 주 회고 강제 의제. **사이징 감쇠 0.5× 폐지** | [코드 = 경고 fan-out + `risk_sizer` dd 곱수 + `risk/review_agenda.py` → 곱수 제거] · 8% 는 σ연 20% 가정 시 3개월 E[MDD] 12.5% 보다 작아 참 엣지도 조기 차단(SH-4.2c) |
| 총위험(heat) | 오픈 리스크 합을 계좌자본 대비 표시. 경고선 6% [prior]. 차단·Allocator 축소 폐지 | [코드 = A13 `PORTFOLIO_HEAT` 차단 + Allocator throttle → 제거] |
| 유효 베팅 수 · 섹터 합산 노출 | 명목 종목 수와 나란히 유효 베팅 수(섹터·팩터 클러스터) 표시. 섹터 합산 경고선 40%·반도체 계열 30% [prior]. 차단 아님 | [코드 = 섹터 라벨만 있음, 합산 집계 미배선 → PLAN MEA-14] · 정답지 v2 "적립 1종목이 집중매매 5건과 맞먹는다는 사실이 화면에 나와야 한다" |
| kill switch | fail-SAFE(부재=inactive, 판독불가=ACTIVE), 매 틱 재읽기, **해제 수동**[코드 `deactivate()` 수동만]. 발동 경로 = 사람이 직접 걸 때 + 판독 실패 안전측 실패만(**손실 자동 트립 폐지**). KR·US 스위치 파일은 각자 루트 [코드 현행 = 교차 판독(어느 하나 ACTIVE 면 US 신규 진입 차단) → **목표: 계좌 독립(§1)이라 교차 판독 폐지, 각자 자기 스위치만**, STR-2]. **청산·보호 SELL 은 kill 게이트 밖** [코드]. **kill 발동 시 미체결 BUY(resting LIMIT·사다리 leg) 전량 취소, 취소 확인 전 신규 상태 전이 금지** [코드 live `order_loop._cancel_resting_buys_on_halt` = 취소 요청 후 `PENDING_CANCEL`(비종결)·취소 불가분은 `UNKNOWN` 고정 · KR shadow `ShadowBook.reap_open_entries_on_halt` = 즉시 회수 · US shadow 는 kill 중 leg 을 남겨 armed-but-denied 를 측정하고 D-day 경계에서 회수] | Pending exposure 계약(`ARCHITECTURE.md` §5-8) |
| 시세 stale | 보유 포지션은 stale 틱에 HOLD(상태 무변경) [코드]. **stale ≥ 5분 지속 → 경고, ≥ 15분 → 신규 진입·피라미딩 정지, ≥ 30분 → 운영자 호출** [코드 `risk/stale_guard.py` 임계 SSOT · 피드 나이 축 · 청산 무접촉]. 15분 단계만 차단(정합성 = 데이터 신선도). 브로커 측 보호 주문 사용 여부는 S5 에서 결정(PLAN LIVE-11) | [prior] · 피라미딩 포지션의 시세 단절 = 스탑 신호 부재 |
| 기능 저하 [목표] | 고장 난 의존성과 직접 관련된 후보·전략·포지션만 fail-closed. CONFIRMATORY/CONTEXT 장애 = UNKNOWN/DEGRADED 표시, 경로 유지. 가격·브로커·계좌 truth 불신 = 신규 위험노출 즉시 금지. 장애를 이유로 무관 포지션 자동청산 금지 | Brain `01_SYSTEM_CONTRACT` Capability Degradation |
| entry pause | 데스크 토글 소유 [코드] | |
| 노출 거버너 | 매수 스로틀 전용(sell-down 영구 기각) [코드] | |
| 상관 집중 | 클러스터 25% 초과를 표시·회고 의제. **0.5× 폐지** | [prior] |
| 연속 손실 | 연패 수는 측정치로만 표시. **0.5× 폐지**, 기계 정지 아님 | [코드 `loss_streak` 축 None → 축 자체 제거, STR-22] |

## 9. 필요 데이터와 활용 (가설 없는 데이터는 수집하지 않는다)

| 데이터 | 가설(무엇을 예측하나) | 소비처 | 상태 | 검증 게이트 |
|---|---|---|---|---|
| KR 외국인·기관 일별 순매수 | 소형주 매집 흔적 → 다음 5~21일 초과수익 | HIDDEN_GEM ③·SUPPLY_LEADER·kr_flow 스케일러 | LIVE(KIS) | **[U]** 종목 단면 예측력 심사 논문 없음 → 리플레이 rank-IC 12개월 t≥2 (PLAN DAT-1) |
| KR 공매도 순보유잔고 | 저잔고+고거래 롱 프리미엄 · 급증은 가격발견(추세역행) | SHORT_SQUEEZE·롱 필터 | LIVE(MDC 인박스, T+2) | US 근거 [C], KR 단면 [U] |
| KR 신용잔고 | 반대매매 압력 → 하방 꼬리 | 리스크 스케일러 | [코드] `strategies.signals.enrich.flow:enrich_credit_balance` → 태그 `CREDIT_BALANCE_DROP`(가중 0) | PLAN DAT-3, 실증 [U] |
| DART 자사주 취득·내부자 거래 | 직접취득+내부자 증가 → 6~12개월 초과수익 | HIDDEN_GEM ③·ACCUMULATE 물타기 예외 B | LIVE(dart_client) | [C] KCMI. 목적 필터(인센티브 제외) 필수. **가용 시각**: provider 가 접수일만 저장해 당일 00:00 으로 stamp [코드 dart_client] → `available_at ≤ decision_at` 필터 도입, 시각 없는 당일 공시는 다음 세션부터 사용(DAT-11) |
| KR 실적·추정치 | SUE 프리미엄·추정 상향 → PEAD | EARNINGS_SURPRISE_DRIFT·품질 ① | LIVE(kr_earnings_calendar 추정 라벨) | CJL 1996 US [C], KR [U] |
| 수출입 동향(관세청·MOTIE) | 품목 수출 → 섹터 지수 선행 | 채점표 ⑤ 보조 배점만 | LIVE(관세청 4서비스) | PLAN DAT-4 PIT 백테스트 전 가중 0 |
| 증권사 리포트 인박스 | 커버리지 유무 판정(소외 ②) | HIDDEN_GEM ② | LIVE | |
| 섹터 RS 수치축 | 섹터 주도 → 종목 RS 리더 | SECTOR_ROTATION·등급 4축 | **MISSING**(KRX 제거 후 omit) | PLAN DAT-2 |
| US Form 4 | **기회적** 내부자 매수(3년 같은 달 반복 = 루틴 제외) → 6개월 상승 | US HIDDEN_GEM ③ | 부분(EDGAR Form 4 수집) | Cohen-Malloy-Pomorski 82bp/월 VW [C]. 정보 가용일(중앙값 +3일) 정렬 |
| US 실적 서프라이즈·추정 변경 | PEAD 7.5%p·추정 상향 9.7%p/년 | US-S05 PEAD | 부분(Finnhub 무료) | [C] CJL. I/B/E/S 기반 서프라이즈가 시계열 모델보다 드리프트 큼 |
| US short interest(FINRA 반월) | 저공매도+고거래 롱 | 롱 필터 | **수집 정지**(FINRA 약관 — 무료 Public 자격 계정 대기(정민님), us_shint·short_volume US 작업 Disabled, `docs/research/2026-10-18-source-terms-addendum.md` C8) | [C] Boehmer 2010 |
| US 8-K·13F·FTD·N-PORT | 이벤트 창·강제매도 판정 재료 · **8-K = KR 공시 화이트리스트와 같은 RISK_ONLY + 촉매**(D5 2026-10-14) | 이벤트 창 태그·ACCUMULATE 예외 A · 8-K Item 표(아래) | LIVE(13F 지연 [U]) | 13F·FTD·N-PORT 가중 0 유지 |
| 매크로 이벤트(BEA·Census 경제지표 일정·금통위 날짜 표·KR 캘린더 — ForexFactory 는 약관 퇴출, `docs/research/2026-10-18-source-terms-addendum.md` D5) | 발표 직후 슬리피지 회피 | 이벤트 창 사이징 다이얼 0.5 [코드 Rust `plan.rs` `MacroDial`: 창 열림 = 1R 예산 ×0.5, 판정 불가 = ×1.0 + `macro_mult_not_ready` 각인 — 판정 불가 때 적용값은 결정 대기] | LIVE(ON) | 효과는 `entry_deny` stage 로 측정 |
| **제외** | AAII·SPDR holdings·뉴스 감성(Alpha Vantage)·Polymarket·인물 레이더 확장·틱 오더플로 | | 수집 중인 것은 표시 전용 유지, 신호 가중 0 | 가설 약함 또는 단타 폐기 |
| 섹터→종목 전파 맵 [목표] | 어떤 섹터가 오르면 영향받는 종목 전부(KR+US ≈ 6,000)를 매핑·기록. `business_relationship_strength`(사업 관계) ≠ `empirical_market_transmission_strength`(실제 시장 반응 전파), KR→US·US→KR 방향 edge 별도 | DAT-2 섹터 RS · Event→이웃 DELTA 스캔 · 포트 집중도 · 대시보드 섹터 드릴다운 | **MISSING** — empirical transmission 은 기존 일봉 원장으로 산출 가능(신규 수집 불요) | PLAN DAT-15 · 예측력 **[U14]** 통과 전 가중 0 |
| 테마·관계 taxonomy [목표] | 리더 종목과 연결된 소형 협력사·가치사슬 종목을 **찾는 속도**(§3-6). 예측력 가설은 없음 — 유니버스 입력·탐색 도구 | `THEME_SCREEN` 유니버스 · 시장 맵 캔버스(ARCHITECTURE §2-c) · 사이드 패널 | **MISSING** — `data/knowledge/theme_taxonomy.v1` 신설(PLAN DAT-18), T2 는 마스터에서 즉시 | 가중 0. 테마 유니버스별 net R 은 **[U15]** — 소스 태그 분리 측정 |
| US 실적·추정·애널리스트·뉴스 감성(Bigdata MCP) · 호가·옵션 체인(Alpaca) | Research Gate 라우팅 근거(정보 이벤트·모순·논지 잠재·논지 갱신) | `research/mcp_research_poc` 섀도우 라우터(839 후보 보존, 후보 삭제·순위·사이징 변경 0) | 실측: Bigdata 100 엔티티 bulk PASS·200 FAIL(안전 batch 100)·483 엔티티 ≈26.4s · Alpaca 100종목 스냅샷 ≈1s · 옵션 5,000계약 ≈1.64s · 3축 병렬 8.89s. `.mcp.json` bigdata 는 `BIGDATA_API_KEY` env 필요 | 역할 = **CONTEXT_ONLY**. UNKNOWN/timeout 은 0·악재·탈락으로 변환 금지. 옵션 역할(HARD/SCORE/INFO)은 **[U13]** |

**데이터 역할·온도 [목표 Brain `01`·`DATA/00`]**: 위 표의 각 축은 전략별로 **두 필드**를 가진다 — **판단 권한** `REQUIRED`(판단 필수, 결손 행동은 전략별 선언) / `CONFIRMATORY`(증분 가치 검증 후 점수) / `RISK_ONLY`(차단 근거만) / `CONTEXT_ONLY`(표시만, authority 0) / `OFF` 중 하나 + **수집 계기** `SCHEDULED`(슬롯·주기) / `EVENT`(사건 때만) 중 하나. (Brain 원문의 `EVENT_TRIGGERED` 는 권한이 아니라 계기 — 아스트라 ②.) 현행 대응: 봉·호가·유동성 = REQUIRED · 수급·공매도·신용·DART 촉매 = CONFIRMATORY([U] 통과 전 가중 0) · 공시 화이트리스트 = RISK_ONLY · 뉴스·리포트·Research Gate = CONTEXT_ONLY · 실적발표·매크로 캘린더 = 계기 EVENT(권한은 원천별). 온도 = COLD(전 유니버스 저비용) / WARM(스캔 통과) / HOT(보유·주문 대기·진입 임계 근접 후보만 — 일반 후보는 WARM) / ON-DEMAND HOT(대시보드 검색). 관심도(Attention)와 온도는 독립축 — 관심이 높아졌다고 불필요한 데이터를 자동 호출하지 않는다. 데이터 선택 순서 = Relevance → Freshness → Cost. **More data is not more truth.**

**원천 × 온도 × 역할 배정(DAT-17, 대표님 2026-09-19 승인 — 원천별 근거·모듈·주기 = `docs/research/2026-09-19-data-plane/`)**:
- REQUIRED: KR/US 일봉(완료 세션, COLD→WARM) · 유니버스·유동성 바닥(COLD 일 1회) · 섹터 마스터·RS·팩터·시장폭·레짐(COLD→WARM, 결측 = `NA`) · KIS 분봉·호가·US KIS 시세(HOT — 후보 대기·보유·주문만, 전 유니버스 금지) · 마켓 클락·비용 모델.
- CONFIRMATORY(가중 0, [U] 통과 시 승격): KR 수급·외국계·브로커·신용·공매도(거래량·잔고) · KIS 재무·DART Piotroski·심층 재무 · US SEC facts·Form 4·FINRA 공매도(분석 큐 → WARM 일 1회 승격) · Finnhub 실적 서프라이즈(PEAD) · 리포트 인박스(소외 판정).
- RISK_ONLY: DART 공시 화이트리스트(WARM 스캔 + 300s 폴 — 상장 전 종목의 당일 I·B 공시, 리드 6e 2026-10-14) · **SEC 8-K Item 표(US, D5 2026-10-14)** · 종목 상태. 당일 촉매(`catalyst_today`)의 "0건" 은 그날 목록을 끝까지 읽었다는 영수증(KR `dart_list_receipts.v1`, US 종목의 SEC 수신 영수증)이 있을 때만 0, 없으면 미확인(`DISCLOSURE_DAY_UNREAD`).

**US 8-K Item → KR 공시 범주 (정민님 D5 2026-10-14 "미장도 똑같은 깊이로"; Item 제목 = SEC Form 8-K 원문 sec.gov/files/form8-k.pdf, SEC 873 (02-25), 2026-10-14 확인; 코드 = `stock_strategy::disclosure::SEC_8K_ITEMS`) [U]**

| Item | SEC 제목 | KR 범주 | 행동 |
|---|---|---|---|
| 4.02 | Non-Reliance on Previously Issued Financial Statements or a Related Audit Report or Completed Interim Review | 감사의견 거절·부적정 | 신규 금지(A11 90일) + 즉시 전량청산 |
| 1.03 | Bankruptcy or Receivership | 부도·회생 | 신규 금지 + 즉시 전량청산 |
| 3.01 | Notice of Delisting or Failure to Satisfy a Continued Listing Rule or Standard; Transfer of Listing | **본문 판별**(리드 6e 10-14): 상장 기준 미달 통지 `DELISTING_DEFICIENCY`·그 밖의 상폐 `DELISTING` = 상장폐지 / 현금 합병·공개매수 상폐 `DELISTING_CASH_OUT` = 같은 8-K 에 **2.01(인수 완료) + 본문의 주당 현금 대가**가 읽혔을 때만 `corporate_action_cash_out`(신규 금지 + 동결, **청산 없음** — 종결·상폐 때 내는 8-K 라 팔 수 있는 주식이 없고 증권사가 대가를 지급, 로트는 증권사 보유·현금으로 닫힘; 화면 "현금 합병 — 상장폐지, 증권사 정산 대기"; 리드 11-04 O-30, LXP 사례), 둘 중 하나라도 없으면 `delisting_merger`(같은 청산, 악재 집계 분리 — 단독 3.01·Chapter 11 뒤 자산 매각 "in cash" 언급 등, 안전 감사 11-04) / 다른 주식으로 전환되는 상폐 또는 대가가 현금으로 적히지 않은 합병 `DELISTING_CONVERSION` = `corporate_action_unfollowed`(신규 금지 + 동결, 자동 청산 없음) / 자발적 이전·후계 발행인 = 기록만 / 판별 불가 | 상장폐지 = **신규 금지 + 즉시 전량청산**(KR 관리종목지정·상장폐지와 같음) · 이전 = 기록만 · 판별 불가 = **신규 금지만**(표지 `listing_notice_unjudged`, 청산 없음). 폴이 3.01 8-K 의 원문(primary document)을 읽어 이벤트에 `item_301`(판별·근거 문구·문서·sha256)로 싣는다; available_at = SEC 접수 시각 그대로, 한 번 판별되면 접수번호로 유지 |
| 3.03 | Material Modification to Rights of Security Holders | 감자·주식병합(역분할은 여기) | 불타기 동결(warn) |
| 3.02 | Unregistered Sales of Equity Securities | 유상증자(희석) | 불타기 동결(warn) |
| 1.01 | Entry into a Material Definitive Agreement | 단일판매·공급계약 | 기록만(10-29 측정 — 촉매 양 폐기). **본문이 회사 주식의 현금 합병·공개매수 계약(주당 현금 대가)이면 `cash_merger_pending` = 신규 금지(나이 무관, 90일 창 밖도) — 같은 회사의 뒤 8-K 가 현금 상폐 3.01, 본문상 회사가 피인수된 2.01, 본문상 **같은 계약일의 합병 계약** 해지 1.02 일 때만 풀림 — 판단 못 하면(미판독·다른 계약·회사가 인수자) 표지 유지(리드 11-04). 보유 로트 관리·청산은 그대로**(리드 11-04 O-30c, LXP: 07-20 $61.20 현금 합병 계약 뒤 10-27 매수) |

- 대응 없음: 횡령·배임(8-K Item 없음, 보도·8.01 정도), 거래정지(거래소 정지는 공시 아님) — US 에는 그 두 범주의 원천이 없다.
- 같은 규칙: 8-K 는 접수(acceptance) 시각부터 쓴다(같은 세션). A11 '깨끗함'은 90일 창이 SEC fetch 영수증(SB-54)으로 덮일 때만 — 덮지 못하면 Unknown → 신규·불타기 `DATA_NOT_READY`(KR 스냅샷 없음과 같다).
- 계기 EVENT(권한은 각 원천에 별도 표기): 실적 캘린더(KR/US) · 매크로 발표 · SEC 8-K 인덱스(가중 0, Research Gate 트리거) · 공시 도착 → 논지 재평가 의제.
- CONTEXT_ONLY: 뉴스(S08 EVENT_CONTINUATION 뉴스급증 축만 CONFIRMATORY) · 실시간 지수/섹터 표면 · 야간시장 · ECOS·관세청·Treasury·연준 H.10·EIA·VIX(KIS)·Alpha Vantage(FRED·Polymarket·AAII·SPDR 미장 경로는 약관 퇴출 — 원장 `docs/research/2026-10-18-free-source-terms.md`·`docs/research/2026-10-18-source-terms-addendum.md`) · 분석 큐 원천(FnSpace·KIS 리서치·DART 문서) · Bigdata MCP(ON-DEMAND, Research Gate 라우팅 후) · Alpaca(HOT 후보 — **DAT-12 US spread/RVOL 생산자 승격 검증 중**).
- OFF: `scan.us_screener_layer`(미장 검색식 층 없음) · 옵션·short flow·매크로 심화·semantic 축(가설 등록 전, U13·DAT-16).
- PIT 계약: 봉·시세 = `pit_cutoff`(완료봉 규칙) 유지 · **이벤트성 원천(공시·뉴스·실적·매크로 발표·8-K)만 `available_at` 필드 도입** — KR DART 접수 시각 없음 → 당일 공시는 다음 세션부터(DAT-11) · US SEC `acceptance` = `available_at` · **재무(KIS·DART·SEC XBRL) = `fiscal_period`·`available_at`·restatement `revision` 보존** — 정정 공시는 새 revision 이지 덮어쓰기가 아니고, TTM 은 당시 공개된 분기만으로 계산(GPT 데이터 handoff 2026-09-20 §7).
- 백업·결손 보충 원천(env 키 5종: NewsAPI·Polygon·Tiingo·Twelve Data·SimFin) 배정 = 같은 폴더 `providers-backup.md`. Polygon(= Massive)은 2026-10-18 수집 중단(919974015) · Tiingo 는 약관 확인 대기(무료 Starter 면 저장 금지 — 정민님 플랜 답 전까지 새로 쓰지 않음).
- **Provider Registry [목표 — GPT 데이터 handoff 2026-09-20 §11·§12·§14]**: canonical field 마다 `primary / fallback / UNSUPPORTED` provider 를 등록하고 한 provider 몰빵 금지. 채택 전 조사 8항목 = entitlement·이용조건 · field inventory · batch/rate 벤치 · timestamp semantics · 과거 coverage · missingness · 비용 · PIT 적합성 — **API 부터 붙이지 않는다**. Provider 호출은 Orchestrator 만 소유(`ARCHITECTURE.md` §6). Failed Evidence 는 별도 registry 가 아니라 §11 trial registry 의 실패 실험·`failed_siblings[]` 로 보존(신설 기각).

**데이터 정직성 계약**(aibrain atlas, 유지): `FACT` / `SURVEY_CONSENSUS` / `MODEL_NOWCAST` / `DERIVATIVE_PROXY` / `DERIVED` / `INTERPRETATION` 을 같은 숫자처럼 합치지 않는다 · 발표 전 저장한 전망치만 서프라이즈 계산에 쓴다 · 결측·stale 을 0·중립으로 바꾸지 않는다 — **datum 품질 어휘 [목표] = `HEALTHY / DEGRADED / STALE / MISSING / UNSUPPORTED / CONFLICTED`**(현행 코드 `EvidenceHealth` LIVE·STALE·EMPTY·BROKEN·OFFLINE·UNSUPPORTED 와 후보 `DATA_STATUSES` OK·WARN·STALE·CORRUPT 를 이 6종으로 정렬, `CONFLICTED` = primary/fallback provider 불일치를 한쪽 채택으로 숨기지 않고 표시; GPT 데이터 handoff 2026-09-20 §1)(스캔은 coverage 낮춰 계속, **진입은 최소 coverage 미달 시 `ABSTAIN_DATA_QUALITY`**) · **보호 청산·위험 축소는 새 데이터·LLM·coverage 실패로 차단하지 않는다** · 외부 축은 `decision_feature_bundle.v1`(score [−1,1]·confidence·evidence_ids, LLM delta [−10,10]·abstain·counter_case)로만 판단에 들어가고 화면·스캔·분석·진입이 같은 `bundle_id` 를 인용한다 · 공시 신호는 이벤트일이 아니라 **정보 가용일**로 정렬 · 크롤링은 공식 API/RSS 우선, 403·429·robots 변경·로그인 요구 시 자동 우회 없이 `BLOCKED` · **LLM 빈칸 ≠ 매매 중단** — timeout·빈 응답·invalid JSON·provider 장애는 결정론 경로를 막지 않는다(입력은 compact packet 배치, 출력은 스키마+confidence+provenance, 변경분만 재분석; `ARCHITECTURE.md` §7).

## 10. 비용 모델 (모든 매도에 무조건 차감, 손절 포함)

| 항목 | KR | US |
|---|---|---|
| 세금 | 매도 **0.20%**(KOSPI 거래세 0.05%+농특세 0.15% / KOSDAQ 0.20%, 2025-12-31 개정 시행령) [C] | SEC Section 31 $20.60/백만(0.00206%, 2026-04-04~, 매도) [C] · FINRA TAF $0.000195/주(캡 $9.79) [코드] |
| 수수료 | 0.015% × 양측 [코드, 토스 실요율 **[U]** 확인 필요] | 0.25% × 양측(KIS US 온라인) [코드, 토스 US 요율 [U]] |
| 슬리피지 | 5bp/측 MARKET [코드]. 소형주 실측 [U] → 리플레이에서 체결 모델 `kr_l1_counterfactual.v3` 로 재측정. [목표: 호가 스트림(§14)으로 실측 대체 — 호가 기반 지정가면 이 항목이 0 에 가까워지고 대신 미체결률을 측정] | 5bp/측 |
| 환전 | 스프레드 [U] | |
| 왕복 손익분기 | KR **MARKET 양측 0.33%**(0.015×2 + 0.20 + 0.05×2) · **LIMIT 양측 0.23%** [코드 cost_model `round_trip_pct`]. 월 2회 왕복이면 세금만 연 4.8% → **매매 횟수 자체가 비용**. 리플레이·net R 은 문서 상수가 아니라 체결 유형별로 코드 함수에서 산출 | US 관측 왕복 평균 0.60%(usdg, MARKET 진입 포함 실차감) [코드]. limit 진입·분할매도·TAF(주당 정액) 때문에 거래마다 다르므로 문서 상수로 쓰지 않는다 |
| PDT | 해당 없음 | **폐지**(FINRA Notice 26-10, 2026-06-04 시행, 회원사 2027-10-20 까지 유예 가능) [C] → 실제 브로커 정책 [U] |
| 시장충격 | I ≈ σ·√(Q/V), 참여율 1% 유지 [C] | 동일 |

## 11. 측정·학습 (엣지 존재 증명이 인프라보다 앞이다)

| 계약 | 규칙 | 근거 |
|---|---|---|
| prior-first vs 측정-후-가중 | **파라미터**(임계·배수·stop 거리)는 문헌 prior 로 즉시 채우고 shadow 에서 조정(빈 값·0 으로 묵히는 것이 금지 상태). **신호의 랭킹·사이징 가중**은 forward 유의 후에만(검색식 family={}·이벤트 창 기록만). 둘을 섞지 않는다 | aibrain 07 prior-first + PITFALLS "측정 없는 가중" |
| evidence-only | 측정 도구는 판정 라벨(HOLD n<30 / REVIEW n≥30)만 내고 **자동 조정 값을 만들지 않는다**. 레지스트리 갱신은 owner 수동. 제안 diff 는 초안으로 병기 가능 | aibrain 07 |
| 권한 승격 | 축·전략은 OBSERVE_ONLY → SHADOW_DECISION → PAPER_DECISION → LIVE_DECISION, 단계마다 PIT 리플레이·누설 검사·coverage·calibration·비용후 성과·DD 가드 통과. 미달 축은 삭제하지 않고 낮은 authority 로 계속 관측. **확률 예측 모델(DDOL-X M 확률 격자, 행동 조건부 outcome 분포)도 같은 사다리** — 초기 = `SHADOW_PROBABILITY_SURFACE`(authority 0, calibration 만 검증) → 통과 후 사이징 곱수 1축 → 진입 권한은 마지막. 확률 단독으로 Entry 결정 금지. **출력 계약** = `model_id · model_version · feature_version · train_cutoff(≤ decision_at 불변) · label_available_at(학습에 쓴 결과가 확정된 시각 — 20거래일 뒤 결과는 그 20일이 지난 뒤에만 학습 가능, ≤ train_cutoff) · decision_at · horizon · p(target-before-stop) · 기대 R · σ̂ · p(stop 도달) · 경로 분위수(horizon 별 가격 p10/p50/p90 — 화면 밴드용, 판단 입력 아님; 시점별 가격 분포로는 목표·stop 선후를 계산할 수 없으므로 p(target-before-stop) 와 별개) · 행동별 이후 경로(즉시 진입 / 리테스트 대기 / 깊은 눌림 대기 / 추가매수 / 관망 각각의 비용·도달 순서·보유 시간·자본 점유·놓칠 확률) · confidence`. confidence = calibration bin 의 표본 n 과 \|예측 p − 실현 빈도\| 로 산출하고 곱수는 그만큼 감쇠한다. **신뢰도 미달 = 곱수 1.0(중립)이 아니라 관망 표시** | aibrain atlas 계약 · Brain `16` TODO · DDOL-X 로드맵 M5→M6 |
| 가설 태그 의무 | 모든 진입에 `source_tag`(§3-1) · `setup` · `catalyst` · `horizon_tag` · `grade` 스탬프. 태그 없는 진입은 측정 모집단 제외 | |
| 측정 모집단 | `alpha_eligible` = CLOSED ∧ outcome 존재 ∧ 비-제외 청산사유(RISK_GOVERNOR_FLATTEN·DATA_STALE_FORCED_EXIT·MANUAL_OVERRIDE·UNKNOWN_RECONCILED_EXIT·EVICTED_NO_STRATEGY 제외) [코드] | 실측: 포함 시 −0.05R FAIL → 제외 시 +0.255R |
| cohort 3축 (+Human/Brain) | setup · `setup|grade`(A>B>C 단조 체크포인트) · strategy_id. shrinkage k=10, 승격 관문 n_closed ≥ 50 ∧ disjoint cohort ≥ 2 ∧ top trade share < 30% [코드]. [목표 4축째 = actor: Human-only / Brain-only / 일치 / 불일치 / Brain 포지션의 Human 조기청산·증액·축소 — 수동 개입의 증분 효과를 분리. Decision Quality(당시 판단) 와 Outcome Quality(사후 결과) 를 따로 기록, PLAN MEA-13] | Brain `13_HUMAN_BRAIN` |
| 검증 3층 [목표] | **L1 Micro Lab** = 구조·관계·전이·근거의 개별·증분 edge(시장 문장 → forward 분포, MFE/MAE, time-to-target/invalidation, ablation) · **L2 Weapon Lab** = 플레이북 전체 수명(Discovery → Scanner → Scenario Factory → Entry → Invalidation → PM → Exit → Outcome, Scanner 만 좋아도 불합격) · **L3 Portfolio Brain Replay** = 여러 플레이북을 동일 시점·동일 계좌·공유 자본에서 동시 실행(독립 전략 수익 단순 합산 금지, 자본 경쟁·집중·기회비용 재현). 속도는 L1 > L2 > L3, 생존자만 다음 층 | Brain `16_BACKTEST_REPLAY_LAB` · PLAN S4 · 계산 = DDOL-X M |
| 버전 축 7 [목표] | 플레이북 · 시장 문법/Scanner · Scenario Factory · PM 정책 · Capital 정책 · 집행/비용 모델 · 데이터/피처 revision. 한 축만 바꾸는 surgical ablation 을 지원하고 실패 실험도 prereg·결과·사유와 함께 보존. 리플레이 입력에 입금·출금·환전 = `CAPITAL_FLOW_EVENT`(P&L 과 분리) | Brain `16` §5 · trial 정의(위 행)와 같은 registry |
| primary 지표 | SWING = 가설별 **net R 기대값**(비용 차감, size-aware 왕복) + 표본 n + CI. 중앙값·p10/p90 병기, 평균 헤드라인 금지 [코드 SC-2 규약]. **[폐지 2026-10-06 — ACCUMULATE 경로 없음, 모든 포지션 = net R]** ~~ACCUMULATE = R 이 없으므로 자본 수익 지표~~(시간가중 수익률·capital-time·MDD·목표비중 달성률, 매수 계획 대비 실행률) 로 분리 평가 — net R 코호트에 섞지 않는다(아스트라 ⑩) | |
| 대조군 3종 | ① 같은 청산 규칙 + 무작위 진입 ② 유니버스 등가중 보유 ③ 지수. 셋 중 하나라도 못 이기면 해당 축 정보 없음 | 사후 선택 편의 차단 |
| 룩어헤드 | reject_time 이후 봉만 · 스캔일 ≤ 거래일 · 공시는 **정보 가용일** 정렬 · 모멘텀 formation 후 1개월 skip [코드 + C] | |
| 과적합 게이트 | 시행 수 N 을 원장에 기록(미기록 백테스트 = 채택 금지). **MinBTL: 5년 데이터 → 독립 구성 ≤ 45개, 2년 → ≤ 7개**. 선택 전략은 DSR 로 디플레이트·PBO 보고 | Bailey-Borwein-López de Prado-Zhu 2014 [C] |
| trial 정의 | trial 1건 = 고유 **실행 명세**(파라미터 벡터 · 유니버스 · 기간 + 버전 축 7: 전략 패키지·PM·자본 정책·체결/비용 모델·데이터 판본·피처 정의 판본·확률 모델 판본) 의 리플레이 1회. 불변 trial registry(append-only, 해시 키)에 등록되지 않은 실행은 존재하지 않는 것으로 본다. 주간 회고의 제안은 trial 이 아니다(등록만). 같은 명세 재실행은 N 을 늘리지 않는다. **실험 계보(overfitting 계보)** 필드: `hypothesis_id · parent_strategy_version · preregistered_change_axis · number_of_variants_tested · data_window · holdout_id · feature_revision · selection_reason · failed_siblings[]` — 최종 W27 만 남기지 않고 W27 전에 죽은 500개도 multiplicity 다(MinBTL/DSR 에 계보를 붙임). **탐색 정책도 provenance**: `wall_clock_compute · generated_configs · evaluated_configs · search_algorithm/version · early_stop_rule · manual_intervention_count`. 결과에는 **엔진 정밀도와 증거 정밀도를 따로 표시**(봉 내 목표·stop 동시 도달 = 모호 거래로 표시하고 가정별 결과 범위, 지정가는 미체결·부분 체결·체결 후 불리한 이동까지 평가, 과거 호가 없는 구간은 시뮬레이터로 대체해 "정확"이라 부르지 않음) | 아스트라 ⑥·⑩ |
| 분기 리플레이 [목표] | 특정 시점에서 **계좌 상태를 복제해 분기**: A 즉시 진입 / B 리테스트 대기 / C 같은 진입에 다른 PM / D 미진입 — 이후 시장 데이터는 동일, 현금·예약금·보유·다음 기회 선택은 분기별 독립. 답하는 질문 = "안 했으면 남은 자본으로 다음 기회를 잡았나", "PM 을 바꿔 오래 보유한 것이 다음 후보 성과까지 바꿨나". 공통 피처는 재사용, 체결·포지션·자본 의존 계산은 분기별 재실행, 체결 난수는 통제. 결과는 체결·유동성 가정 아래의 비교이지 인과 증명이 아니다 | 아스트라 ⑧ · L3 의 기본 기능 |
| 반증·property 검증(수익 전에) [목표] | 미래 데이터를 뒤에 붙여도 과거 판단 불변 · 사건 중복 도착에 주문 중복 0 · 중간 저장 후 재시작 = 연속 실행과 동일 · 일괄 계산과 사건별 계산에서 같은 조건이 같은 순간 성립 · 부분 체결·취소 중 자본 중복 배정 0 · 전략 버전 교체에 기존 포지션 정책 불변 · 무관한 Context 추가가 전략 intent 를 바꾸지 않음 · 공유자본 경쟁 없는 fixture 에서 전략 disable 이 타 전략 결과를 바꾸지 않음 · 비용 증가 시 net P&L 이 이유 없이 개선되지 않음 · 동일 event tape + semantic fingerprint → 동일 intent/order 순서 · Candidate 만료 후 과거 Scenario 재활성 없음 · kill/entry pause 가 보호 SELL 을 막지 않음 · UNKNOWN 을 0/neutral 로 바꾸는 경로 = 실패. 수익성 보장이 아니라 "의도한 전략을 일관되게 실행한다"는 증거. Python↔Rust 일치만으로 부족 — 사람이 계산 가능한 작은 사례와 독립 기대값 필수 | 아스트라 ⑨-③ · GPT 2차 §12 · S4·S7 acceptance |
| Golden Decision Tape [목표] | terminal equity 비교가 아니라 시점별 `market fact ids → candidate transition → scenario revision → entry/PM intent → capital decision → order intent → fill → position mutation → outcome` 순서를 저장하고 ① 정확한 event 수 ② 정확한 순서 ③ semantic fingerprint ④ 허용 수치 오차 ⑤ terminal accounting 불변식으로 검사. DDOL-X parity 도 이 Tape 로(lifecycle shortcut 즉시 검출). **replay_hash = H(event tape ids + semantic fingerprint + seed + ordering_key + engine build hash + platform/numeric mode + fill model · corporate-action revision · calendar revision · initial account state · adapter capability profile)** 를 모든 run 에 각인(hash domain 확장 = GPT 4차 §5) — 같은 hash 는 재실행 없이 결과 캐시(Lab 속도), 다른 결과가 나오면 결정론 위반 검출. **결정론 경계**: DETERMINISTIC CORE = `Event Tape → Grammar → Strategy → Scenario → Capital → Intent`, NONDETERMINISTIC EDGE = provider·네트워크·브로커·OS·사람 — edge 는 timestamped event 로 바꿔 core 에 주입하고, 라이브 비결정성을 parity 포기의 핑계로 쓰지 않는다. `HUMAN_DECISION_EVENT` 도 replay 입력: 같은 당시 상태에서 Brain-only 반사실과 Human 개입 실제를 분기 리플레이. **Semantic Parity**: Backtest/Shadow/Live 는 Strategy·Scenario Factory·Capital 정책이 SAME 이고 시계(모의/실)·사실(PIT/라이브)·집행 어댑터(시뮬/반사실/브로커)·체결 생성자·reconcile 만 다르다 — 동일 input tape 에서 동일 intent 순서가 Golden | GPT 2차 §10·§11 |
| No-Trade 반사실 기억 [목표] | 미진입도 당시 이유와 함께 저장: `candidate_id · strategy/version · why_not · missing_condition · data_quality · capital_denial · competing_opportunity`. **반사실 3종으로 분류**: `POLICY_COUNTERFACTUAL`(전략 조건 때문에 안 삼) / `CAPITAL_COUNTERFACTUAL`(전략은 샀어야 하나 자본 경쟁 탈락) / `EXECUTION_COUNTERFACTUAL`(주문했으나 미체결·부분 체결) → Discovery / Strategy / Capital / Execution 품질을 따로 측정. `why_not` 은 결정론 코드만(정본 = IMP-70 §15 9종, 코드 `stock-runtime::no_trade` 와 동일): `DATA_NOT_READY · FAMILY_MISMATCH · ENTRY_NOT_TRIGGERED · SAFETY_DENY · CAPITAL_DENY · LIQUIDITY_DENY · EXPIRED · COMPETING_OPPORTUNITY · THESIS_INVALIDATED` — 9번째 `THESIS_INVALIDATED` = 진입 전 시나리오 무효화(가드 `entry.invalidate` 발화)로 안 산 것, 반사실은 `POLICY_COUNTERFACTUAL` 만(무효화 규칙이 손실을 막았는지를 트리거 규칙과 분리 측정). UI/LLM 은 설명할 뿐 이유를 창작하지 않는다(개정 2026-09-23: 라벨 계약 통일 · 2026-09-24: 9번째 코드, 임계·사이징 무변경 — §16 기록). outcome label 은 나중에 별도 생성("왜 안 샀냐" 회고의 hindsight 과적합 차단). **outcome 규칙(대표님 확정 2026-09-27)**: 결정 시점 뒤 10 거래일 창 · 봉이 진입가에 닿으면 체결로 보고 · 같은 봉이 진입가와 stop 을 다 닿으면 stop 먼저 · 한 번도 진입가에 닿지 않으면 0R · 수수료 차감 전(gross) | GPT 2차 §15·3차 §14 · 현행 deny 원장 확장 |
| 학습 row 가용성·calibration 등록부 [목표] | 모든 학습 row 에 `feature_available_at_max · label_window_start · label_window_end · label_available_at · training_cutoff` 보존, 겹치는 forward horizon 누설 검사(purge/embargo 를 써도 availability 메타가 정본). **Calibration Registry**: `model/version · feature revision · horizon · action · regime/context slice · calibration window · n · Brier · log loss · reliability error · sharpness · tail calibration · valid_from/valid_until` — 사이징 소비자는 raw p 가 아니라 **`calibrated_distribution_id`** 를 받고, 표본 부족은 parent calibration shrink 또는 ABSTAIN. **정확도 + 효용 둘 다 통과해야 Capital 에 닿는다**: Brier/log loss 외에 기대 net R·tail loss·trigger 확률·기회비용·자본 점유의 calibration 검증 | GPT 3차 §12·§13 · 4차 §15 · U12 |
| 월간 변경 창 | frozen cutoff = 판정 창 개시 전 마지막 거래일 종가. 채택 규칙의 `effective_at` = 다음 거래일 장전 주 스캔(국장 08:15~ KRX 공개 직후 · 미장 21:00)부터. cutoff 이후 데이터로 채택 판정을 바꾸지 않는다 | |
| 판정 시점 | 월 단위 독립 관측 12개 후 t ≥ 2. 그 전에는 PENDING(방향 언급 금지) [코드 SC-2] | |
| 승격 Tier | Tier 1(Phase 1 졸업) n≥30·net≥0·MDD k≤1.5·편중≤50% / Tier 2(실자본) CI 하한>0·Sharpe≥0.4·MDD k≤1.2·편중≤40%·DSR 0.95·PBO 0.20 [코드 risk/plan 계약] | |
| 규칙 변경 주기 | **월 1회**, 직전 구간 아웃오브샘플. 주간 회고는 규칙 변경 장치가 아니라 **실행 준수 점검 장치** | 주마다 바꾸면 N 이 매주 증가 [C] |
| 킬 룰 | 12개월 관측 후 net R CI 상한 < 0 인 가설은 자동 중단(태그 소스 폐기) | |
| 방향 등급 현황 | KR sdg.r1 17/24 UNDETECTABLE · US usdg.r2 116 FAIL(IC +0.002) [코드] → 확률 어휘 표시 금지 유지 | 정직 |

- **연구 유효성·승격 거버넌스 [목표 — IN-0017, `plan/MEA.md` MEA-15]**: 데이터 구간 = DEV / VALIDATION / FINAL_UNTOUCHED(승격 직전 제한 횟수만 개봉, holdout_id 별 개봉 원장 append-only) · holdout 을 본 뒤 전략·피처·PM·비용모델이 바뀌면 그 holdout 은 더 이상 untouched 가 아니다 · Shadow 튜닝도 데이터 사용(같은 기간을 다시 OOS 라 부르지 않는다) · promotion evidence bundle(trial lineage·failed_siblings·버전 축·untouched 결과·realistic/stressed Shadow) · 미달 전략은 NO_NEW/RETIRED 로 이동하되 결과 삭제 금지 · 수익성 기준과 플랫폼 correctness 기준은 서로 덮지 못한다.
- **Shadow 체결 모델 acceptance [목표 — IN-0013 §6, 사다리 80]**: MARKET = spread + size-aware slippage + 수수료·세금 · LIMIT = touch=fill 금지(큐·가용 물량이 없으면 precision tier 를 명시하고 no-fill/partial/adverse-selection arm 을 함께 산출) · 갭·VI·세션 경계·정지 반영 · 주문 지연·판단 지연 반영 · 과거 호가 부재 구간은 EXACT 라 부르지 않음 · Shadow P&L 과 decision quality 분리 저장 · 같은 intent 에 **ideal / realistic / stressed 3 arm** 비교 가능 · 승격(LIVE-8)은 realistic/stressed arm 기준. Shadow 수익이 체결 가능성을 과대평가하면 100 이후 튜닝 결과가 live 로 이어지지 않는다.

## 12. 일과표

[목표: 아래 고정 시각은 Session Engine(KRX·NXT·US 거래 가능 상태 소유)의 **세션 프로파일 체크포인트**이지 로직 상수가 아니다. 장중은 FULL/DELTA/EVENT/STREAM 모드와 P0~P5 우선순위가 시각을 대체한다 — `ARCHITECTURE.md` §2-b]

| 시각(KST) | 시장 | 동작 | 현행 슬롯 대비 |
|---|---|---|---|
| 08:15~08:30 | KR | **주 스캔** — 전 거래일 KRX 일봉이 공개되는 즉시(KRX Open API 공개 = 다음 날 07:30~08:15, 2026-10-06 실측): 일봉 적재 → 셋업 사실·검색식 입력·시장 폭·분석 유니버스·핵심 스크린 연쇄(`kr-morning-chain`) → 러너가 일봉 도착에 반응해 후보·등급·시나리오 갱신 → 개장 30분 전 장중 레인 준비. 장 시작 전 준비 완료가 기준(대표님 2026-10-06 "그렇게 문서 고치고") — 08:15 에 공개가 늦으면 09:20 재시도가 같은 연쇄를 돈다 | [레거시 07:00 `_SCAN_SLOTS` `premarket` 은 폐기 — Rust 러너는 고정 07:00 패스가 없고 일봉 도착(60초 탐침)에 반응. 07:00 판단이 필요해지면 전날 20시 뒤 KIS 일봉 경로(별도, 미구현)] |
| 09:00~15:20 | KR | 진입 자동 집행(시나리오 큐), 관리 루프. 장중 감시 스캔 09:06·10:00·11:30 은 **신규 후보 추가가 아니라 기존 시나리오 갱신·rescue** | [코드 mode `INTRADAY_UPDATE` → `execute_live_scan(enqueue_update_only=True)`: 큐에 이미 활성인 (symbol, playbook) 키만 갱신, 후보 파일·거절 원장은 그대로 산출] |
| 15:40 | KR | 세션 감사·저널 확정 | 유지 |
| 16:00~16:40 | KR | EOD 배치(verdict·review·digest·improvement) | 유지 |
| 20:20~21:00 (ET 07:20) | US | **주 스캔**(전일 US 마감 확정값 위에서) | [코드 2026-10-07] Rust 러너는 시각 슬롯이 아니라 새 US D1 세대가 들어오면(60초 탐지) 스캔한다 → 확정 재수집 `STOCK Ingest D1 US final`(ET 07:20 = KST 20:20, 서머타임 해제 뒤 21:20) 뒤가 실질 주 스캔. 07:15 KST 아틀라스 적재는 시간외 진행 중의 잠정치. 미 동부 기준 예약은 `scripts/ops/us_task_clock.py` 가 서머타임 전환 때 옮긴다. (구 Python `_SCAN_SLOTS us_premarket` 21:00 은 퇴역) |
| 22:30~05:00 | US | 진입 자동 집행(REGULAR 게이트), 관리 | 유지 |
| 03:00 | 공통 | cohort 배치 | 유지 |
| 일요일 10:00 | 공통 | **주간 회고**(§13) | [코드 `_SCAN_SLOTS` `weekly_review` 10:00~12:00 · 요일 게이트가 일요일에만 연다 · 수동 진입점 `scripts/run_weekly_review.py`] |
| 매월 첫 일요일 | 공통 | 월간 판정(규칙 변경 창) | [코드 `weekly_review.v1.monthly_decision_window` = 그 주 회고 산출에 `is_window` 로 각인 · 판정·적용 실행은 사람] |

## 13. 주간 회고 (일요일)

산출 1건 = `data/learning/weekly_review/<주 끝 날짜>.json`(`weekly_review.v1`) + 텔레그램 요약 [코드 `learning/measurement/weekly_review.py` · 러너 일요일 슬롯이 durable-before-notify 로 fan-out] + `/api/weekly_review` JSON [코드]. **데스크 화면 카드는 미배선**(JSON 노출까지).

| 절 | 내용 |
|---|---|
| 손실 3분류 | 매 손실 거래를 ① 규칙 위반(실행이 명세와 다름 — 예: 스탑 미집행·추격 진입) ② 규칙 준수했으나 규칙이 틀림(같은 셋업 반복 손실, 가설 net R 음수 추세) ③ 규칙 준수·규칙 맞음·정상 분산 으로 판정. **①②만 행동 항목**, ③에 반응하면 노이즈 과적합 [코드 4통: ①`rule_violation`(원장 재현 가능한 불변식 위반 2종 = 손실 ≥1.5R · 최종 스탑 < 진입 스탑) ②`rule_wrong`(그 주 같은 셋업 n≥3 ∧ net R 합 음수) ③`normal_variance` + §11 측정 제외 사유는 `data_execution_defect` 로 분리. **추격 진입 등 원장에 흔적이 없는 위반은 미판정**] |
| 규칙 준수율 | 진입·청산·사이징의 명세 일치율. 위반 건은 원인(코드 결함 vs 데이터 결손)까지 [코드 = 1 − ①건수/alpha_eligible 청산 · 표본 0 이면 사유로 blank(100% 아님) · 진입 거절 사유 분포 병기] |
| 가설 스코어보드 | 소스 태그·셋업·촉매·지평별 net R·n·CI·대조군 대비 [코드 = setup·strategy 2축 net R 합·평균·n. **CI·대조군·소스태그/지평 축은 미배선** — 주 단위 표본으로는 승격 판정을 하지 않는다(cohort/promotion 소관)] |
| 포지션 리뷰 | 보유 종목마다 논지·무효화 조건·다음 액션·재평가 기한(원장 사실만, LLM 은 요약·날조 금지) [코드 = `stock-surface` `ui.runtime_holding_events.v1`(Rust 러너 보유 × 수집 캐시, 시장별 — 못 읽으면 ABSENT/NOT_READY + 강제 의제 1건) 보유 심볼·축 + ACCUMULATE 재평가 기한(러너 원장에 생산자 없음 = ABSENT). **논지·무효화 문장 투영은 미배선**(`analysis.position_narrative` 가 따로 소유) · LLM 호출 0] |
| 포트폴리오 | NAV·KR:US 실배분 vs 목표·클러스터 노출·heat·DD·입금 사건 [코드 = `capital_view.v1`(실계좌 NAV·명목 대비 괴리·입금 원장). **KR:US 실배분·클러스터·heat·DD 는 미배선**] |
| 다음 주 계획 | 관심종목 갱신·만료·이벤트 캘린더(실적·배당락·매크로)·사이징 곱수(레짐; DD·연패는 §5-3 5축 밖 → 표시만, STR-22) [코드 = 최신 후보 파일의 미보유 A 등급 + `ui.runtime_holding_events.v1` 축 전량(시장별 · 배당락 = 소스 부재 `ABSENT`). **매크로 캘린더·사이징 곱수는 미배선**] |
| 규칙 변경 제안 | ②로 분류된 항목만. **적용은 월간 판정 창에서만** [코드 = ②로 분류된 셋업 목록을 `status=PROPOSED_ONLY` 로 올릴 뿐 문장·수치 제안을 만들지 않는다. 승인 전 파라미터 변경 0] |

## 14. 집행

- 현재 **Shadow**: 반사실 체결(`PaperBroker`·`kr_l1_counterfactual.v3`), 실주문 0. 주문 계약은 브로커 중립 `BrokerOrderClient` Protocol 6항(예외 2종·미확정 취급·게이트 무조건·tick 정렬·재시도 금지·주문ID fail-closed) [코드].
- 실집행 경로(별도 승인 S5): 같은 주문표 계약 위에 토스 주문 어댑터. 현재 토스 클라이언트는 GET 전용 allowlist·주문 endpoint 0 [코드]. 승인 전까지 봇은 주문표를 만들고 owner 가 토스 앱에서 수동 집행, 봇은 토스 GET 체결 이력으로 대조.
- Live 게이트 = `PLAN.md` §6 전부 + 대표님 명시 승인.
- **집행 프로세스 [목표 — IN-0011 · 대표님 승인 2026-09-20]**: broker credential·submit/cancel/replace·idempotency·broker reconcile·partial fill 상태·집행 안전 재검증은 Rust `stock-execd` 단독 소유(`ARCHITECTURE.md` §2 목표 프로세스 모델). `stock-runtime` 은 `OrderIntent` 만 생성한다. 토스 = read-only thin Python 어댑터(전체 `stockbot` import 0); S5 토스 주문 어댑터는 실거래 승인 시 `stock-execd` 안에 둔다.
- **부분 체결·재시작 복구**: 스타터·leg·피라미딩 주문마다 order_id·계획 rung id·누적 체결량·잔여 예약 리스크를 포지션 원장에 영속한다. 재시작 시 rung 귀속은 잔고 차분이 아니라 order_id 로만 판정하고, 귀속 불가 체결은 `UNKNOWN_RECONCILED`(신규 진입 차단·보호 청산 허용) [코드 현행 = position-level 잔고 기준 → S8 D Rust position/execution 에서 구현]. **주문 단위 귀속(리드 결정 2026-10-21, 정민님 위임)**: 브로커 일별주문 행이 우리 주문번호(ODNO)를 명시한 누적분은 그 주문의 체결로 보고 무명 단계(`unnamed:<order>:<누적>`, 원가 = 브로커 평균가 증가분, 계좌 불리 방향 반올림)로 lot 에 한 번 기록한다 — lot 합계 = 브로커 보유면 MATCHED(이익 실현·사다리 추가 허용). 뒤늦은 건별 통보는 이름만 붙이고(AttributeFill = 경제 효과 없음) 수량을 다시 더하지 않는다. 계기: 10-21 KR-PAPER-1 068270 38주가 체결통보 해독 실패로 일별행 대사만 받아 lot 없이 손절이 거부되는 상태였음(wk/paper-attr-1021 bd9ad6640).
- **집행 권한 모드 [목표]**: `REPLAY / SHADOW / LIVE_DRY_RUN / LIMITED_LIVE / PRODUCTION_LIVE` + **`PAPER`**(대표님 2026-10-04: KIS 모의투자 계좌로 실제 전송, 실돈 0 — `is_real_money()=false`·`submits_to_broker()=true`, 전송 허가 = `PaperVenueAuthority`(전송 스위치 `KIS_PAPER_SUBMIT`·계좌 라벨·승인자)이며 실거래 잠금 `ENABLE_TRADING ∧ CONFIRM_LIVE_TRADING ∧ approval` 과 독립, 실거래 승인으로 PAPER 를 열 수 없고 PAPER 로 실거래를 열 수 없다. 시나리오·진입 판단은 1회, OrderIntent·lot·사다리·자본 장부는 계좌(venue)별. 실계좌 전환 = 같은 코드에 venue 종류·네임스페이스·LIMITED_LIVE 승인만 바꾼다. PLAN LIVE-13). 초기 목표는 전 전략 SHADOW. 승격은 운영 게이트(무인 안정성·parity)와 전략 게이트(§11 Tier)를 분리해 독립 판정(PLAN LIVE-3). Execution 만 broker submit/cancel/reconcile 과 실제 fill 의 authoritative state 를 소유하고 Entry/PM/LLM/Graph 는 broker 상태를 직접 진실로 확정하지 않는다. 상태 = `INTENT → PREFLIGHT → SUBMITTED → ACK → PARTIAL → FILLED | CANCELLED | REJECTED | UNKNOWN_RECOVERY`, unknown 은 재발사 전 reconcile.
- **주문 취소 상태 [코드 `stock-execution` FSM]**: 취소 요청은 `PENDING_CANCEL`(브로커 확인 대기)을 거쳐 `CANCELLED` 또는 `REJECTED`(브로커가 취소를 거부·이미 체결)로만 끝난다. 부분 체결 뒤 취소는 체결분 귀속 유지. `execution_semantics` 계약 버전은 1.0.0 유지(대표님 결정 2026-09-23).
- **호가 기반 지정가 집행 [목표, 대표님 2026-09-19]**: HOT 스트림(`ARCHITECTURE.md` §2-b STREAM)의 호가 잔량·스프레드를 보고 스타터·본진입·사다리 leg·TP 의 지정가를 **어느 호가에 걸지** 정한다(시장가는 §5-1 확인 게이트 통과 후 돌파 즉시 진입과 보호 청산에만). 이득 = 슬리피지(KR 왕복 0.33% → 0.23%, §10) · 코인은 메이커 수수료. 대가 = 미체결 → 정책: 지정가 유효 창(트리거 밴드·시간) 밖이면 회수하고 체결을 발명하지 않는다(§5-2 갭 규칙과 동일), 미체결 leg 는 `PENDING`·`UNKNOWN` 상태로 원장에.
- **Intent Netting [목표]**: `전략 intents → Position Coordinator(lot owner) → 계좌 Capital Brain → Intent Netter → Execution`. Netter 는 동일 종목 BUY/SELL 상쇄·self-cross 방지·중복 cancel/replace 병합·**lot attribution 보존**·브로커 주문 최소화(예: W01 ADD +20, W07 EXIT −30 → 브로커 delta SELL 10). **귀속 2층 분리**(GPT 4차 §8): `INTENT_ATTRIBUTION`(+20/−30, 전략 의도) ≠ `EXECUTED_ALLOCATION`(실제 −10 에만 체결·비용). 내부 상쇄분은 `INTERNAL_NETTED` 로 브로커 비용 0 — 가상 +20/−30 을 실제 fill 처럼 기록하면 존재하지 않은 회전율·수수료를 만든다. L2 전략 단독 반사실 비용은 별도 계산.
- **Fill Attribution Ledger [목표]**: `BROKER_FILL`(계좌×종목 net 진실)과 전략 귀속을 분리 — `VIRTUAL_FILL_ALLOCATION[] = strategy_id · scenario_revision · lot_id · allocated_qty · allocated_fee · allocated_slippage · allocation_rule_version`. L2(전략) 성과와 L3(포트) 성과가 이것으로 갈린다.
- **Reconciliation FSM [목표]**: `EXPECTED_STATE` vs `BROKER_OBSERVED_STATE` 상태 = `MATCHED / LAGGING / DIVERGED_KNOWN / DIVERGED_UNKNOWN / RECOVERING / MANUAL_INTERVENTION_REQUIRED`. UNKNOWN 에서 재발사 금지, 재시작 시 브로커 truth(보유·미체결)로 reconcile 후 resume.
  - **매수 UNKNOWN 은 보유분 보호를 막지 않는다 (SB-50, 리드 46 2026-10-13 — 검수 D-1).** 보유 중인 lot 의 **매수** 주문(진입·사다리 leg·불타기) ack 를 잃으면 lot 은 동결하지 않는다. 그 매수만 미확인으로 두고 **모든 매도(보호 ③·마감 fallback·사람 보호 명령·공시 청산·재량 EXIT·익절·트레일)를 허용**하며, 수량은 확정 보유분이 상한이다(매도 = 위험 축소). 새 매수·불타기·사다리 재무장은 그 매수가 대조로 확정될 때까지 막는다. **매도** 주문의 UNKNOWN, 보유 0 lot 의 매수 UNKNOWN, 주문을 특정할 수 없는 UNKNOWN 은 지금처럼 lot 을 동결하고 대조로 푼다. 모의 매도 UNKNOWN 은 60 s 뒤 사람에게 넘기고 알린다(SB-49). 설계 `docs/research/2026-10-13-sb50-unknown-buy-design.md`.
  - **장부와 브로커가 어긋난 lot 은 보호 매도만 (`LOT_CONTRADICTION`, G3 8차 A-1 F-A · safety 재확인, 리드 2026-10-19)**: 장부가 받지 못한 실행 사실이 lot 을 동결하면 대조 전까지 그 lot 의 다른 사실은 미루고, 판단은 보호 매도(손절 터치 · 사람 보호 명령 · 보호 기한)만 낸다 [코드 gate 행 `g1` = `contradicted AND NOT class_protective`(gate.toml:132)]. 수량 상한 = min(lot 원장, max(0, 브로커 보유 − 같은 종목 다른 열린 lot 원장)) — 브로커 답은 동결 시각 뒤 관측 · 유효 · 대조 중 아님일 때만 쓰고, 아니면 원장만으로 상한을 잡아 `GATE_FROZEN_SELL_LEDGER_ONLY` 를 기록, 브로커가 그 몫을 하나도 갖지 않으면 보류 [코드 `rust/stock-host/src/composition/runner.rs:16529` `frozen_sell_ceiling` · `rust/stock-host/src/composition/manage.rs:8680` · gate 행 `g7c`(gate.toml:247)]. 보호·전량 매도(동결 전에 낸 것 포함)가 한 주도 못 팔고 끝나면 그 끝은 대조까지 미루지 않고 바로 적용한다 — EXITING 에 갇히지 않고 보호 판단을 다시 하며 `LOT_CONTRADICTION` 으로 올린다; 체결은 여전히 대조 뒤 [코드 `manage.rs:10082` `frozen_sale_ended_unsold`]. 장부가 결정을 거부한 내부 오류는 동결이 아니라 `GATE_DECISION_FAULT` — 그 결정만 버리고, lot · 원인마다 처음 한 번, 이어지면 1분에 한 번까지 누적 횟수와 함께 올린다 [코드 `manage.rs:9851` `contained` · `:4375`].
  - **보호 매도가 체결 0 으로 끝나면 재발행 대기**(리드 2026-10-19): 거래소가 스스로 끝낸 보호 매도(런타임의 취소 요청 · 전송 · 사람 표지 없음)는 거절된 보호 매도와 같은 재발행 대기(1초부터 두 배, 상한 60초)를 거친다 — 체결가마다 바로 다시 내지 않는다 [코드 `manage.rs:10567` `exit_cancelled` · `:8723` `back_off` · `:9040` `UNSOLD_CANCEL`].
- **Shadow 2종 [목표]**: `DECISION_SHADOW`(라이브 데이터·주문 0·intent 까지) → `EXECUTION_SHADOW`(같은 intent + 호가·체결로 반사실 fill) → Broker paper/dry → Live. 전략 판단 오류와 fill 시뮬레이터 오류를 분리한다. 현행 shadow 는 두 번째에 해당(`kr_l1_counterfactual.v3`).
- **스캘핑 재검토 조건**: 과거 실패는 스캘핑을 스윙처럼 다룬 규칙 실패(익절 없음·손절까지 방치·본절 청산)였으나, §0 반증(데이트레이더 지속 수익 1% 미만 [C])과 KR 지정가 왕복 0.23% 비용 벽 때문에 **주식에서는 부활하지 않는다**. 재검토 경로 = 코인 격리 랩(메이커 수수료 ≈1/5~1/10, 24시간, 스트림 무료; 규칙 = 고정 TP 사다리·초/분 time-stop·본절 대기 금지·1R 극소)에서 비용 차감 net R CI 하한 > 0 을 12개월 관측한 뒤 이 문서 5단 절차로. 그 전까지 주식 STREAM 은 집행·보호에만.
- **Human Decision Ledger [목표]**: 토스에서 대표님이 수동 집행한 BUY/SELL/ADD/REDUCE 는 `HUMAN_DECISION_EVENT` 로 귀속하고 당시 Brain 상태(후보·시나리오·포지션·시장·이벤트 맥락·Brain intent)와 함께 영속한다. 봇 포지션을 사람이 바꾸면 Brain 판단으로 위장하지 않고 `BRAIN=HOLD, HUMAN=SELL` 처럼 둘 다 남겨 `HUMAN_BRAIN_DIVERGENCE` 를 만든다. Human action 도 즉시 규칙을 바꾸지 않고 §11 승격 절차를 탄다(PLAN MEA-13 · LIVE-4).

## 15. 자체 검증 없이는 채택 금지([U] 목록)

| # | 항목 | 검증 방법 |
|---|---|---|
| U1 | 외국인·기관 순매수의 종목 단면 예측력 | 리플레이 rank-IC, 12개월 t≥2 (DAT-1) |
| U2 | ~~시간 손절 5봉/0.5R 임계~~ — **대표님 결정으로 폐지(2026-10-06)**, 측정으로 닫은 항목 아님 | — |
| U3 | 본절 arm — 구조 우선(§7-1 1순위) vs 0.75R 폴백 vs 구 0.35R 고정 비교 | 동상 |
| U4 | 구조 스탑 vs ATR 스탑 비교 | 동상 |
| U5 | 스타터 1/3 vs 전량 대기 | 동상(놓친 기회 vs 스타터 손실) |
| U6 | 수급 streak 5일 임계 | 동상 |
| U7 | 토스 수수료·환전 스프레드·소형주 슬리피지 실측 | 실체결 표본(수동 집행 단계) — 내가 못 하는 이유: 대표님 계좌 우대율 |
| U8 | 브로커 PDT 유예 적용 여부 | 토스 정책 확인 — 대표님 |
| U9 | KR 공매도 잔고·수급 공표 시차 | KRX 공표 규정 확인 |
| U10 | Minervini/O'Neil "2~3% 상승 시 추가" 원저 | 원서 확인 후 인용, 그 전엔 [S] |
| U11 | 과열·냉각 상태기계(`NORMAL → WARM → HOT → OVEREXTENDED → EXHAUSTION_RISK → WATCH_FOR_COOLDOWN`, 재활성 = COOLED ∧ STRUCTURE_HELD; 과열 = 삭제 아닌 상태) — `OVERHEAT_COOLDOWN_IDEA_2026-09-17.md` | L1 Lab: 과열 판정 후 1/3/5/10D forward return·drawdown, COOLED+STRUCTURE_HELD 이후 성과. 진입 규칙 변경이라 통과 후 5단 절차 |
| U12 | 확률 격자(state × horizon × barrier) calibration — DDOL-X M `dxm.rs` v0 는 BTC 5분봉 빈도표 | `SHADOW_PROBABILITY_SURFACE` 로 KR/US 일봉에서 reliability(예측 확률 vs 실현 빈도) 12개월, bin 별 n·오차 기록 · `train_cutoff ≤ decision_at` 룩어헤드 검사 · 곱수 1축 A/B(있음/없음, §11 출력 계약). 통과 전 authority 0 |
| U13 | US 옵션 축(유동성·방향·IV·포지셔닝·이벤트) 의 전략별 역할 HARD_GATE / SCORE_MODIFIER / INFO_ONLY. **가설 목록 = Options Intelligence v1**(GPT 데이터 handoff 2026-09-20 §5, 채택 = 목록만·가중 0·역할 OFF 유지): Evidence 12 = `option_liquidity_score · delta_weighted_call_put_imbalance · unusual_volume_z · volume_to_oi_z · atm_iv · iv_percentile · front_back_term_slope · put_call_skew · oi_strike_concentration · gamma_exposure_proxy · stock_option_divergence · earnings_iv_premium` · Context 6 = `OPTIONS_BULLISH_CONFIRM / OPTIONS_BEARISH_CONFIRM / OPTIONS_DIVERGENCE / VOL_EVENT_PRICED / PIN_RISK / SQUEEZE_POSITIONING` · 처리 = 유동성 필터 → 만기 버킷 → moneyness/delta 버킷 → 실적 분리 → 자기 이력 정규화 → 단면 정규화 · dealer gamma 부호는 공개 OI 만으로 확정 사실이 아니므로 proxy + `model_version·assumption·uncertainty` 보존 · KR 개별 옵션 없는 종목 = `UNSUPPORTED` | feature 개별 섀도우 → 합성 score 는 prereg 후. 임의 가중 금지(Brain `DATA/05`). 역할은 Weapon 별 선언, global HARD_GATE 금지 |
| U14 | 섹터→종목 empirical transmission 의 예측력(§9 전파 맵) | 리플레이: 섹터 충격 → 종목 지연 반응 rank-IC, 12개월 t≥2. 통과 전 가중 0 |
| U16 | 잡주 하드 거르개 문턱(J1 매출 +20 % 면제 · J3 3건/+30 %, US +20 %/+10 % · J6 2건 · J7 −54.3 % · J8 1,000원/$1 — 동전주는 기록만, 스팩만 거름(G2 감사 L7))과 판정 실행의 세션 규칙(판정 세션 또는 그 직전) · F4 품질의 '판정된 규칙 ≥ 1' | `scripts/research/junk_selection.py`(S1 사건표 위 같은 날·같은 변동성 무작위 대비, DEV/VAL) — 입력 J 판정 패널 생산 대기(T4). 통과 전에도 거르개는 켬(정민님 10-18 #1), 측정은 효과 보고 |
| U17 | 스토리 점수: 항목 가중 · 맥락별 w(0.35·0.30·0.45·0.50) · 커버리지 0.5 · 뉴스 어조(3일 호재 − 악재) ±2 · 종목 등급 전용 표(성장 .20 · 서프라이즈 .15 · 공시 .15 · 테마 .15 · 수급 .10 + .10 · 뉴스 .15) · 종목 등급 컷(G2 감사 M5·M9) | Shadow 전방 n ≥ 100 마다 재보정(탐색 횟수 기록, FLOW §1-3) |
| U18 | 관리 프로필 수치: 단타 급등 2 ATR · 3분의 1 · 스윙 트레일 쿠션 0.3 ATR · TP1 선 쿠션 0.3·D · 강한 띠 강도 ≥ 4.159 · 긴 윗꼬리 50 % · 거래량 앞 20봉(최소 5) · CVD 덮음 50 % · 재매수 대기 5거래일 · 띠 판단 창 M15/H1 3봉 · D1 1봉 · TP1 최소 거리 안 띠 판정 안 함(E + 1.0·D) · 지나간 띠 2틱 · 단타 장중 과열 봉(범위 ≥ 2 M15 ATR · 시간대 거래량 ≥ 3배 · 평단 위 → 손절 = 그 봉 저점)(G2 감사 M3·L10·L2) | 옛 규칙의 반사실을 기록과 대조(FLOW §1-7 측정) — 측정 확인 없이 구현(정민님 10-18) |
| U19 | 위험 유형 표 T-I 150 · T-II 125 · T-III 100 bp × 등급 한 칸 · 섹터 추종 ×0.5 | V6 회차(2026-10-19) 패키지의 Shadow 표본 |
| U20 | 악재 1/3 축소 비율 | Shadow '축소 안 했다면' 반사실 |
| U15 | `THEME_SCREEN` 유니버스(§3-1·§3-6)에서 나온 후보의 net R 이 전체 유니버스 후보와 다른가 — 테마별·소형(시총 하위 절반)별 cohort | §11 소스 태그 분리 측정, n_closed ≥ 50, 대조군 3종. `valid_from` PIT 준수 확인 |

## 16. 감사 기록 (2단 codex 계획 감사)

- **1회차 2026-09-14 16:5x~17:4x KST** · `codex-cli 0.154.0` · `codex exec -s read-only -c model_reasoning_effort="high" -` (프롬프트 = 적대 반증 10항목, 코드 대조 포함) · 결과 **S0 7 · S1 9 · S2 6 · S3 1 = 23건**, 전건 채택.
- 채택·반영 요지: ① 문서 곱수 4종 코드 미반영 → §5-3 명시 + STR-14 ② 사다리 잔여 + 피라미딩 동시 커밋 → §7-1 leg 회수 규칙 ③ leg2 MARKET vs LIMIT → §5-2 주문 유형·갭 규칙 ④ ACCUMULATE 와 missing-stop 게이트 충돌 → §5-1·§7-2 예외 명시 ⑤ DD 8% 현행 hard block ⑥ kill 수동 해제 ⑦ **kill 시 resting BUY 미취소(S0)** → §8 + STR-15 ⑧ 시세 stale 보호 규칙 → §8 ⑨ SWING 60일 미구현 → STR-16 ⑩ TTL 달력 vs 거래일 → §4 ⑪ 90일/12개월 review 스케줄 → §7-2 ⑫ KR/US 분리 equity → §1 현행 차이 ⑬ 입금 flow-adjusted HWM → §1 ⑭ **DART 공시 00:00 stamp 룩어헤드(S0)** → §9 + DAT-11 ⑮ 08:30 슬롯 부재 → §12 ⑯ **KR 왕복비용 0.24→0.33%(S0)** → §10 ⑰ US 0.60% 해석 → §10 ⑱ `pyramid_add_unwired` 표기 → §7-1 ⑲ max_positions None → §5-1 ⑳ regime 곱수 vs ACCUMULATE 게이트 순서 → §7-2 진리표 ㉑ 부분체결·재시작 복구 → §14 ㉒ trial 정의·월간 창 경계 → §11 ㉓ §16 공란 → 본 기록.
- 기각 0건. 감사 로그 원문 = 세션 scratchpad `codex_plan_audit_out.md`(5.9MB, findings 블록만 `*.findings.txt`).
- **3단 구현 전 2회차 감사 필요**: S3 전략 배선 착수 시 이 문서 diff 로 재감사.
- **2026-09-19 개정(대표님 승인)**: 정답지 v2 정본 반영(§1 계좌 분리·§5-1 HARD_GATE 17종·§5-3 곱수 5축·§7-1 본절 구조 우선·§8 손실 한도 표시화) + Brain 골격 `[목표]` 이식(§3-5 시장 문법·§4 revision·§5-2 상태·§7-2 논지 영향·§9 역할/온도/전파 맵·§11 검증 3층·§12 세션 프로파일·§14 권한 모드/Human 원장·§15 U11~U14). 코드 정렬 = PLAN STR-2·STR-20·STR-22. 2회차 감사는 이 개정 diff 로.
- **2026-09-20 코덱스 아스트라 계획 감사(문서 읽기, 코드 무수정)**: 7건 중 6 채택·1 부분 채택 — ① HARD_GATE 6종/17종 불일치·상관 §6 상한 잔재 ② REQUIRED 결손 행동 혼재(전략별 열로 분리) ③ ACCUMULATE 사이징 계약 신설(§7-2) ④ taxonomy 시각을 PIT 4시각+`approved_at`+revision 으로 ⑤ 결정 스냅샷 보존 계약(ARCH §2-b) ⑥ 백업 예산 시간당·공유 재계산·Massive 라벨 ⑦ §11 경로 분위수·성능 목표 측정 조건. OWN-10(계좌 완전 독립·5축)·OWN-11(규칙 정렬 먼저) 종결.
- **2026-09-20 아스트라 2차(전략 플러그인 심화) 채택**: §3-5 전략 패키지 계약(구성 10항·정의≠인스턴스·모듈 조립+버전 고정·상태 3단·포지션 버전 고정·관리 책임자 1·컴파일러·단일 실행 엔진·S7 acceptance 5건) · §3-6 리플레이 2모드 · §6 초기 stop 0.4/0.5 ATR 대조 항목 · §7-1 계획 손실 vs 실현 손실 · §7-2 ACCUMULATE 매수 계획(균등 12·예정/실행/보류·미체결 포함) · §9 권한 5 + 계기 2 · §11 trial 실행 명세·정밀도 표시·분기 리플레이·반증 검증·ACCUMULATE 자본 수익 지표·`label_available_at`·행동별 경로. PLAN S7 재정의(패밀리 1:1:1 → Family 1:N Strategy).
- **2026-09-20 GPT 2차·3차 감사 채택**: 2차 P0(스캔 원칙 문장·BP-5·STR-21 구형 제거) · P1(Semantic ABI+fingerprint·Capability Manifest·Plug-and-Play 7·정적 검사 17·Scenario 불변 revision·lot owner 1) · P2(Golden Decision Tape·Semantic Parity·property 13·No-Trade 기억·Context 사다리) · P3(Family 히스테리시스·Capability Registry·조건부 청구권 3단·Risk Geometry·의미 지표) · 3차(ordering_key·clocks 3종·IDEAL_PIT/DELIVERY 리플레이·Intent Netting·Fill Attribution·Reconciliation FSM·instrument_id·Arrow 벤치 분리·실험 계보·label 가용성·Calibration Registry·반사실 3종·Shadow 2종). 3차 §0 "정본 미반영" 은 **작업 트리 vs HEAD** 차이(미커밋)로 판정 — read-after-write 규칙을 `DEVELOPMENT.md` §2 에 추가. Claude 추가 제안: 계약 코드 SSOT+import-time 가드 · 문서↔코드 참조 테스트 · `decision_deadline_ms` · 자본 2단계 커밋 · `replay_hash` 캐시 키.
- **2026-09-20 GPT 4차 채택**: 제안 5개를 좁힘 — 계약 = schema-first 3층(PROPOSED…DEPRECATED, IMPLEMENTED 이상만 runtime enum) · deadline = ms+class+miss_policy(PM 보호는 ABSTAIN 금지) · 자본 = saga(UNKNOWN 시 해제 금지·부분 체결 filled 만 DEPLOYED) · replay_hash domain 확장 + 결정론 경계 · ordering_key = `engine_delivery_seq` primary(3차 timestamp 사전식은 GPT 자체 정정) · 귀속 2층(INTENT vs EXECUTED, INTERNAL_NETTED 비용 0) · Plug-and-Play 숨은 결합 5 · classifier/commit 정책 버전 축 · Candidate identity + discovery_epoch · corporate action 4분리 · Human override 분기 replay · 탐색 정책 provenance · calibration 효용 · why_not 코드 7 · 복구 벤치 R1~R5 · 권위 2층(`DEVELOPMENT.md` §3). 3차 §0 원인은 "HEAD 판독" 단정이 아니라 관측 시점 불일치 + 감사 provenance 부족으로 정정. 성능 대결(같은 5 Strategy Package 를 더 적은 예외·더 강한 invariant 로) 수락 — `research/lab/GPT_FEEDBACK/CLAUDE_REPLY_3_2026-09-20.md`.
- **2026-09-20 대표님 결정 handoff(GPT 경유) 반영**: eligible_families = 범용 선택 계약 채택([U] 해제) · THEME_SCREEN = OPTIONAL 기본 · 테마 30 = seed(lock 금지, registry ≠ ABI) · Runtime Profile = IR 옆 실행환경 계약(Strategy 층 아님) · 패키지 3층(authoring → IR → executable) · stop ≠ invalidation(ACC 무효화 3축 REQUIRED) · S08 = unseen generalization fixture 로 보류(정본 미기재).
- **2026-09-20 GPT 데이터 handoff 채택(대표님 위임 "괜찮으면 채택")**: 4건 중 3 채택·1 부분 — ① 품질 어휘 6종(§9 정직성 계약, `CONFLICTED` 신설·현행 enum 정렬) ② Provider Registry(§9, 조사 8항목·primary/fallback/UNSUPPORTED) — Failed Evidence Registry 신설은 기각(§11 trial registry 실패 보존과 중복) ③ 재무 restatement revision(§9 PIT 계약·DAT-11) ④ Options Intelligence v1 = U13 가설 목록만(§15, 가중 0·역할 OFF 유지). 원문 = `research/lab/GPT_FEEDBACK/GPT_DATA_INTERPRETATION_HANDOFF_2026-09-20.md`.
- **2026-09-20 IN-0011 언어·도구·저장·프로세스·이관 확정안 반영(대표님 결정 5건: 언어별 패키지·이관 A~H 로 OWN-11 대체·3층 유지·GPU v1 제외·토스 read-only thin)**: §3-5 산출물 매핑(strategy.toml → IR → spkg.pb + manifest, 포지션 pinning) · §14 집행 프로세스(`stock-execd` 단독) · `ARCHITECTURE.md` §2 프로세스 모델·§2-b 언어/도구/성능 우선 원칙·§3 저장소 형태+이관표·§6 목표 레이아웃 · PLAN BP-9·S4·S8·STR-2/20/22 · `DEVELOPMENT.md` §2 · 전역 `PROJECT_LAYOUT.md` §1. 원문 = `aibrain/intake/IN-0011.md`(applied).

- 2026-09-23 `why_not` 어휘 통일(§11 377행 7종 → IMP-70 §15 8종): 계획=본 개정, 계획 감사=self-reviewed, no cross-model(codex 미가용, 라벨 계약이라 임계·사이징 변경 0), 구현=`rust/stock-runtime/src/no_trade.rs` 가 이미 8종만 수용, 코드 감사=lead 대조, 백테스트=해당 없음(측정 라벨).
- 2026-09-24 `why_not` 9번째 코드 `THESIS_INVALIDATED`(§11 379행): 계획=본 개정(대표님 결정 ⓐ '권장대로' — 진입 전 무효화 규칙의 효과를 트리거 규칙과 분리 측정, 저장 행 0 인 지금 추가 비용 최소), 계획·코드 감사=code-reviewer(opus) 독립 검수(끝 추가·기존 8종 순서/Ord/serde 불변·POLICY 외 반사실 거부 전 생성 경로 확인, [OK]), no cross-model(codex 릴레이 미가동), 구현=`no_trade.rs` 끝에 append + POLICY 전용 검사, 백테스트=해당 없음(측정 라벨, 임계·사이징 변경 0).

## 17. 코드 대조 (2026-10-19, T1.10 — 문서 = 코드)

> 기준 = `wk/ff-t1` d4596af92(빌드는 리드 맥 회차). 각 줄의 정본 = 표의 절, 설계 = `plan/impl/FLOW-1018.md` 의 같은 번호 절. 새 규칙은 없다 — 코드가 하는 일과 그 결정이 10-06 · 10-12 · 10-13 의 무엇을 바꿨는지만 적는다. 판단 표 판 = gate.2026-10-19.4 · exit.2026-10-19.1 · pm.2026-10-18.6 · ladder.2026-10-19.1 · compose.2026-10-18.9.

| 규칙 | 절 | 코드 (파일:줄 · 표 행) | 결정 변경 (날짜) |
|---|---|---|---|
| 잡주 하드 거르개 J1–J8 (KR · US) | §2 | `rust/stock-analysis/src/junk.rs:63`·`:90`–`:119` · `selection.rs:539` · `rust/stock-host/src/composition/junk_filter.rs:319` · gate `g12j` · 동전주 기록만 `junk_filter.rs:353` | 10-13 '거르개는 기록만'의 예외 = 1차 필터(정민님 10-18 #1), J8 동전주 = 기록만(G2 L7 10-18) |
| 스토리 · 결합 점수 C = w·S + (1 − w)·P · 목록 | §3-1 · §3-3 | `rust/stock-strategy/src/playbook/story.rs:49`·`:53`·`:68`·`:245` · `score.rs:97`–`:113`·`:1633` · `rust/stock-host/src/composition/candidate_lists.rs:129`·`:507` | 10-13 곱수 → 등급 한 칸 · D 진입 없음(10-13) → 점수 = C(10-18 #3), 뉴스 = 어조(10-18 ②) |
| 셋업별 핵심 지표 표 V2 → V3 · 종목 자체 점수 S · A·B 만 진입 | §3-3 | `rust/stock-strategy/src/playbook/score.rs` `ScoreTables::V3`·`table_v3`(모름 0.5 중립 · 눌림 200일선 이격) · `ScoreTables::V2`·`table_v2` · `story.rs` `STOCK`·`stock_story` · `registry/policy.rs` `PLAYBOOK_SCORE_V2` · 패키지 `[scenario] score_policy_ref`(C6(d) 새 버전, 공장 V1 S07 · S08 제외) · gate `g19c4`·`g19c5` · `plan.rs` `EntryGrades` | 10-13 플레이북 × 레짐 문헌 가중표(규칙 .9, 이전 버전 패키지에 동결) → 10-25 셋업별 등가중 [U] 표 하나 + 종목 자체 S(정민님 O4), 진입 A · B 만 |
| 셋업 유형 위험 표 · 섹터 역할 | §4-1 ① · §5-3 · §6 | `rust/stock-host/src/composition/plan.rs:504`·`:551` · `rust/stock-host/src/composition/plan/role.rs:23` · `plan.rs:2163` · 12판 `risk_budget_policy_ref` | 10-12 사다리 L = NAV 4 % × 등급 → 유형 표(10-18 #4′), 패키지 선언 10-19(V6 회차) |
| V6 패키지 회차 · US 사다리(금액 비 — 플래너 2:1:1, 10-25) | §3-2b · §4-1 ② | `rust/stock-strategy/src/policy_params.rs:202` · `strategies/packages/S03S_SWING_PULLBACK_BUY/1.3.0/strategy.toml:200`·`:227`·`:228` · S12–S14 1.0.0 | 10-12 리드 결정 7 '미장은 국장 뒤' → 10-14 parity · 10-19 `["KR", "US"]` |
| T4 진입 보류 = 모든 T4 쌍 | §4-1 ④ | `rust/stock-host/src/composition/scan/entry.rs:342` · `rust/stock-data/src/structure/setup_entry.rs:80`·`:88` · ladder `l3` | 10-12 v1.15-b C3 만 → 10-19 V6 판 전 T4 쌍, 창 = 시간, 걸린 단일 진입은 거둠 |
| 악재 1/3 축소 · 흡수 반등 추가 | §7-1c · §7-1b | exit `x1r` · `rust/stock-host/src/composition/manage/judge/disclosure.rs:213` · pm `b7_absorb` · `rust/stock-position/src/event.rs:348` · 되돌림 `manage.rs:10445` | 10-06 ⑤ 전량만 → 그 밖 악재 1/3(10-18 #5), 사람 취소 = 다시 안 냄 · 못 판 몫 = 대기 뒤 다시(10-19) |
| 지지 확인 본절 | §7-1 보정 | pm `b1s_true`·`b1s_struct`·`b1f` · `manage.rs:7586` · `rust/stock-features/src/families/zone.rs:196` · `rust/stock-strategy/src/playbook/pm.rs:116` | 10-06 1′ MFE 1.5R 폴백 본절(V4 lot 그대로) → 플레이북 lot 지지 확인(10-18), 비용 KR 30 · US 60 bp(10-19) |
| 단타 · 스윙 두 프로필 · TP1 선 · 강한 띠(돌파 · 거부 · 애매, CVD 실측만) · 재매수 대기 5거래일 | §7 원칙 · §7-1 보정 · §7-1d | `rust/stock-strategy/src/playbook/profile.rs:474`·`:93`–`:144`·`:709` · `tp1.rs:43` · `manage.rs:7373` · exit `x3g`·`x11`·`x11r`·`x12`·`x13` · PM_RULE `pm.rs:107` | 10-06 '고정 익절 없음' · TP1/TP2 폐지 → 플레이북 lot 의 TP1 선 · 띠 판단 익절(10-18), 보유 시간 · 고정 비율 익절은 그대로 없음 |
| 보유 중 셋업 신호 | §7-1b | pm `b5_held_brk` · `manage.rs:7324` · gate `g12a` | 10-18(FLOW §1-8) — 새 진입 아님, 같은 불타기 가드 · 10-25 V1 핀 lot 만(`pyramid_rule_v1`) |
| 눌림 저점 불타기(V2 핀) | §7-1b | pm `b5_pb` · `rust/stock-features/src/families/held.rs` `d1_pullback` · `manage/judge/levels.rs` `pyramid_pullback_stop` · `manage/judge/lot.rs` `pullback_stop_keeps_average` | 10-25 정민님 O16(FIX-1025 H6) — TP1 뒤 · 고점 돌파 조건 삭제, 추세 유지 · ATR 0.75 눌림 · 저점 확인 · 손절 = 저점 − 0.25 ATR · 새 평단 ≤ 손절 |
| 사람의 취소(ORDER_CANCEL · HTS) | §7-1 보정 · §7-1c | `rust/stock-host/src/composition/manage/profile.rs:189` · `manage.rs:10515`·`:10556` | 리드 결정 10-18(그 세션 익절 보류) · 10-19 HTS 판단 = 취소 사실만, 프로필 없는 lot = `PM_PERSON_CANCELLED_SALE` |
| 동결 lot 보호 매도 · 체결 0 보호 매도 · 결정 오류 | §14 | gate `g1`·`g7c` · `runner.rs:16529` · `manage.rs:8680`·`:10082`·`:10567`·`:9851` | G3 8차 A-1 · safety 재확인(리드 10-19) — 이전 = 동결 lot 의 모든 판단 보류 |

## 참고 (1차 출처만)

- Original Turtle Rules — tradingblox.com/originalturtles/originalturtlerules.pdf
- Odean 1998 JF, Are Investors Reluctant to Realize Their Losses — doi 10.1111/0022-1082.00072
- Coval & Stafford 2007 JFE, Asset Fire Sales — NBER w11357
- Kim & Park 2019 Sustainability 11(17):4797, 한국 팩터 투자 수용한계
- Kim, Park & Park 2013 AJFS, 소외주 리포트 tipping — doi 10.1111/ajfs.12014
- 자본시장연구원 2023 자사주 취득 공시 효과 — kcmi.re.kr report_no 1523·1525
- Boehmer, Huszar & Jordan 2010 JFE 96(1):80-97, The Good News in Short Interest
- Cohen, Malloy & Pomorski 2012 JF, Decoding Inside Information
- Chan, Jegadeesh & Lakonishok 1996/1999, Momentum Strategies / The Profitability of Momentum Strategies
- Jegadeesh & Titman 1993 JF, Returns to Buying Winners and Selling Losers
- Kaminski & Lo 2014 JFM 18:234-254, When Do Stop-Loss Rules Stop Losses?
- Bailey, Borwein, López de Prado & Zhu 2014 Notices of the AMS, Pseudo-Mathematics and Financial Charlatanism · The Deflated Sharpe Ratio
- Barber & Odean 2000 JF, Trading Is Hazardous to Your Wealth · Barber, Lee, Liu & Odean, Do Day Traders Rationally Learn
- Akepanidtaworn et al. 2023 JF, Selling Fast and Buying Slow
- 증권거래세법 시행령 제5조(2025-12-31 개정) · 농어촌특별세법 제5조①5호 · SEC Release 34-104909 · FINRA Regulatory Notice 26-10 · SEC Release 34-105226
- DeMiguel, Garlappi & Uppal 2009 RFS, Optimal Versus Naive Diversification
