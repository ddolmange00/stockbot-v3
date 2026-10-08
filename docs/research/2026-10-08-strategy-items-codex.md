# 전략 열린 항목 조사 — Codex 조사 보고서 (2026-10-08)

> 대표님 2026-10-08 결정("12번은 Shadow 확인 뒤 제대로 연구·조사, 조사는 Codex 에 병렬로")에 따라 리드(4f)가 `codex exec -s read-only`(gpt-6.1-sol, effort high, 약 23분)로 맡긴 읽기 전용 조사의 최종 출력 원문. 채택 결정이 아니라 증거·측정 설계 정리이며, 코드 사실 주장은 파일:줄 인용 — 사용 전 현재 코드와 다시 대조한다. 외부 사실 중 미확인은 [U].

대표님, 아래는 **선택을 대신하는 권고안이 아니라, 선택에 필요한 증거와 측정 설계를 정리한 연구 보고서**입니다. 우선순위는 예상 수익 영향과 준비도를 바탕으로 한 정성 판단이며, 입증된 수익 순위가 아닙니다.

확인한 저장소 기록만으로는 **S04 1.4.0 Shadow가 실제로 가동 중이라고 확인할 수 없습니다.** 최신 STATUS는 릴리스 설치에서 러너·패키지 단계를 제외했고, 1.4.0 활성화를 Shadow 시작 시점의 작업으로 남깁니다. 따라서 아래 실험의 시작점은 가동 확인 이후입니다. 이는 현재 프로세스가 반드시 정지했다는 주장과는 다릅니다. [STATUS.md:9](C:/Users/ddolm/orca/stockbot-v3/aibrain/state/STATUS.md:9), [STATUS.md:10](C:/Users/ddolm/orca/stockbot-v3/aibrain/state/STATUS.md:10)

## 공통 측정 계약

아래에서 **공통 경제성 측정안**이라고 부르는 것은 다음 사전등록 초안입니다. 이번 읽기 전용 조사에서는 원장 등록이나 실험 실행을 하지 않았습니다.

- **시작점과 표본:** 시장별로 1.4.0 활성 패키지·설정 지문, 최근 heartbeat, 후보→주문 의도→체결→관리 기록이 연결되는 첫 세션을 T0로 지정합니다. 이후 첫 60거래일은 개발, 다음 60거래일은 검증, 그 뒤 12개월은 최종 홀드아웃으로 잠그는 안입니다. 이미 열어 본 연구 구간은 개발 자료로만 취급합니다. 변경의 영향을 받은 기회와 종료 거래가 부족하면 `INSUFFICIENT`로 남깁니다.
- **주지표:** 동일 후보 기회와 동일 사전 위험 예산에서 비용 후 순 R 차이를 비교합니다. 체결된 거래만 비교하지 않습니다. 정상적으로 확인된 미진입은 별도 집계하고, 자료 결손은 0으로 바꾸지 않습니다. 중앙값·p10/p90, 큰 승자 포착률, 미체결·부분체결, 자본 점유와 시장별 계좌 순손익도 공개합니다. 정본의 전략 평가 모집단과 전체 계좌 결과를 구분하고 제외 사례를 숨기지 않습니다. [STRATEGY.md:469](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:469), [STRATEGY.md:473](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:473), [MEA.md:138](C:/Users/ddolm/orca/stockbot-v3/plan/MEA.md:138)
- **시점과 비용:** 완료봉, 당시 명부·기업행위·공시 판본, 공개 시각과 시스템 수신 시각을 보존합니다. 현실적 체결을 주결과로 삼고 스트레스 비용에서도 확인합니다. 실제 호가가 없는 과거 구간은 정확한 체결이라고 부르지 않습니다. 비용은 문서의 고정 왕복률 대신 거래별 코드 모델을 사용하고, 실제 브로커 요율 미확인 부분은 `[U]`로 둡니다. [MEA.md:132](C:/Users/ddolm/orca/stockbot-v3/plan/MEA.md:132), [STRATEGY.md:457](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:457)
- **판정과 다중검정:** 확인적 비교의 제안 합격선은 순 R 차이의 다중검정 보정 95% 신뢰구간 하한이 0 초과인 것입니다. 같은 자료에서 고른 변형은 한 검정군으로 묶어 Holm 보정을 적용하고, 실패한 변형까지 탐색 계보에 남깁니다. 이것만으로 승격하지 않으며, 정본의 표본·월간 관측·대조군·Tier 조건도 충족해야 합니다. 신뢰구간이 0을 걸치면 미결정입니다. PBO 행렬이 없으면 `NOT_RUN`입니다. [STRATEGY.md:470](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:470), [STRATEGY.md:474](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:474), [STRATEGY.md:484](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:484), [MEA.md:151](C:/Users/ddolm/orca/stockbot-v3/plan/MEA.md:151)
- **현재 선행 결함:** 단계 1 연구 실행은 창 종료 때 보유 중이면 `WINDOW_ENDED_HOLDING` 실패를 남깁니다. 보유 중 평가 봉인, 홀드아웃 식별자 거절, L2/L3 비교 실행과 완전한 입력 핀은 단계 2 과제로 기록돼 있습니다. 보유 시간 청산을 폐지한 전략에서는 미종료 포지션을 버리지 않는 평가 봉인부터 필요합니다. 평가일 가격으로 미실현 손익을 계산하는 것은 청산 규칙이 아닙니다. [MEA.md:163](C:/Users/ddolm/orca/stockbot-v3/plan/MEA.md:163)

## §3 D-(가) — 미국 검색식의 거래대금 문턱과 상한가 대응

- **질문:** 미국의 거래대금 급증·테마 검색식에 어떤 달러 문턱을 적용할지, 한국 가격제한 제도에 의존하는 조건을 미국에서는 어떻게 정의할지가 핵심입니다. 문서의 `(d)+(b)`는 “상승 여유 조건의 미국 적용 정리”와 “달러 문턱 설정”이라는 두 변경을 묶은 안입니다. 둘의 효과를 분리해야 합니다. [결정 문서:138](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-05-owner-decisions.md:138)

- **현재 코드·데이터:** 미국 엔진은 `UNSTATED`를 사용하며 거래대금 하한이 없고 KRX 가격제한 엔진도 실행하지 않습니다. 따라서 원화 값을 환산하는 문제만은 아닙니다. 테마 검색식에도 `NOT_LIMIT_UP_NEAR`가 있고, 상한가 임박 검색식은 근접 태그 자체를 요구합니다. `UPSIDE_ROOM` 하나를 처리해도 모든 미국 검색식의 미판정이 해소되지는 않습니다. [derive_grade.rs:211](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/derive_grade.rs:211), [engines.rs:91](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/screen/engines.rs:91), [screeners.rs:341](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/screen/screeners.rs:341), [screeners.rs:358](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/screen/screeners.rs:358)  
  실제 디렉터리에서는 미국 D1 월 파티션이 2010년부터 존재하지만, 이것이 당시 전 종목·상폐 종목·명부의 완결성을 뜻하지는 않습니다. 기존 검색식 연구는 짧고 겹치는 관찰 구간이며, 고정 2R 익절·20거래일 청산·TAF 생략을 사용했습니다. 현재 1.4.0 수익성 증거로 재사용할 수 없습니다. [기존 연구:119](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-04-scan-setups/README.md:119), [기존 연구:133](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-04-scan-setups/README.md:133)

- **근거가 될 증거:** 후보→등급→시나리오→진입→체결의 각 단계에서 미국 미판정 원인을 먼저 분해해야 합니다. 거래대금은 실제 거래대금과 종가×거래량 대용치를 구분하고, 유니버스 ADV와 당일 검색식 문턱도 분리합니다. 미국 LULD는 한국의 일일 상한가와 다른 제도이므로 “상한가 임박”을 그대로 대응시키기 어렵습니다. 새로운 급등 대응 검색식은 별도 가설입니다. [LULD 공식 설명](https://www.luldplan.com/)

- **사전등록 측정안:** 첫 비교는 가격제한 조건의 적용 범위 정리만 하고 달러 문턱은 고정합니다. 다음 비교는 같은 적용 범위에서 문서의 급증 1,000만 달러·테마 500만 달러 안과, 과거 자료만 사용하는 분위 문턱 한 안을 비교합니다. 분위값은 개발 구간에서 결과 수익을 보지 않고 통과율 기준으로 정한 뒤 동결합니다. 기간·홀드아웃·판정은 공통 경제성 측정안을 따릅니다. 두 변경의 결합 효과를 추가로 보면 새 시험으로 등록합니다.

- **위험·함정:** 현재 종목만 과거에 돌리는 생존 편향, 현재 테마·섹터의 소급 적용, 수정주가와 원 거래량의 혼용이 큽니다. 문턱을 낮춰 후보가 늘었다는 사실이나 높여 승률이 올랐다는 사실만으로 큰 순수익을 입증할 수 없습니다.

- **선행 조건:** 미국 1.4.0 Shadow 기준선, 검색식별 미판정 원장, 과거 명부·기업행위·거래대금 품질 확인이 필요합니다. STATUS의 과거 시점 준비도 탐침에서 나온 미국 전부 차단은 세대 커밋 시각에 따른 탐침 인공물로 기록돼 있으므로 실제 시장 데이터 부재와 섞으면 안 됩니다. [STATUS.md:10](C:/Users/ddolm/orca/stockbot-v3/aibrain/state/STATUS.md:10)

- **우선순위 제안:** **높음.** 좋은 종목을 검색·분류하는 범위와 스타터 자격에 직접 영향을 줍니다.

## §6 — FINRA 공매도 잔고·거래량으로 미국 스퀴즈 입력 만들기

- **질문:** FINRA의 공매도 잔고 변화가 미국 후보 선정에 추가 정보를 주는지, 일별 공매도 거래량은 별도의 유용한 특징인지가 질문입니다. 잔고 감소, 공매도 거래 비중, 스퀴즈 압력은 같은 개념이 아닙니다. 한국의 “잔고 감소 미판정 유지” 결정은 다시 열지 않습니다.

- **현재 코드·데이터:** 미국 잔고 생산자는 있고 `short_cover_finra`를 만들지만, 러너는 이 미국 태그를 읽지 않습니다. [screen_inputs.rs:760](C:/Users/ddolm/orca/stockbot-v3/rust/stock-analysis/src/screen_inputs.rs:760), [runner_inputs.rs:129](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/runner_inputs.rs:129)  
  확인한 8·9월 원시 Parquet의 기준일은 **2026-08-31과 2026-09-15 두 개**였습니다. 수만 피처 행과 반복 생산 시각을 독립 잔고 관측으로 세면 안 됩니다. [9월 manifest:3](C:/Users/ddolm/orca/stockbot-v3/data/lake/features/features/market=US/scope=INSTRUMENT/set=us_shint/period=2026-09/_manifests/gen-0000000002.json:3)  
  특히 코드의 `SHORT_LOOKBACK=5`와 달리, 계산 함수는 두 관측만 있어도 최초 관측까지 비교합니다. 생산자도 그 결과를 결정 가능한 태그로 내보낼 수 있습니다. 따라서 현재 표지가 반드시 “5관측 전 대비 변화”라는 보장은 없습니다. [inputs.rs:49](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/screen/inputs.rs:49), [inputs.rs:403](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/screen/inputs.rs:403), [screen_inputs.rs:803](C:/Users/ddolm/orca/stockbot-v3/rust/stock-analysis/src/screen_inputs.rs:803)

- **근거가 될 증거:** FINRA 공식 설명상 short interest는 월 두 차례의 포지션 자료이고, daily short volume은 거래 흐름입니다. 일별 거래량에는 당일 청산된 공매도도 포함되며 잔고로 누적할 수 없습니다. 공개 일별 자료의 시장 범위도 전체 거래소 통합 자료와 구분해야 합니다. [FINRA 설명](https://www.finra.org/investors/insights/short-interest), [FINRA 정보 공지](https://www.finra.org/sites/default/files/2019-07/information-notice-051019.pdf)  
  필요한 증거는 공개 이후에만 사용한 잔고 변화가 기존 가격·거래량 조건을 넘어 비용 후 성과를 설명하는지입니다. 분할·정정·발행주식수 변화와 과거 종목 식별을 함께 통제해야 합니다.

- **사전등록 측정안:** 먼저 최신 관측 포함 최소 6개 기준일을 요구하여 “5관측 전 대비”를 고정합니다. 기준선과 잔고 감소 30% 태그 추가 한 안만 비교하고, 일별 short volume은 별도 시험으로 둡니다. 역사 자료는 공개 시각이 증명된 구간만 개발·검증에 사용합니다. 공개 시각이 없는 백필은 수신 이후 관측 자료로만 취급합니다. 최종 판정은 공통 경제성 측정안에 따르고, 잔고·거래량·days-to-cover 변형 전체를 탐색 계보에 기록합니다.

- **위험·함정:** 정산 기준일을 공개일처럼 사용하는 누설, 짧은 창을 긴 창으로 표시하는 오류, 정정된 이전 잔고의 소급 사용이 있습니다. 절대 잔고는 대형주 효과를 담을 수 있고, 잔고 감소가 향후 상승을 뜻하지도 않습니다.

- **선행 조건:** 최소 관측 깊이, 공개·수신 시각, 분할·정정 처리, 미국 일별 거래량의 실제 적재 범위 확인이 먼저입니다. 일별 거래량 provider 코드는 존재하지만 실제 사용 가능한 이력의 완결성은 이번 조사로 확정하지 않았습니다. [market_trackers.py:19](C:/Users/ddolm/orca/stockbot-v3/python/stockbot_io/providers/us/market_trackers.py:19)

- **우선순위 제안:** **중간.** 선정 정보가 될 가능성은 있지만 현재 확인한 잔고 창이 짧고 수익 효과도 미측정입니다.

## §7 L — 추격 강등·즉시 진입·눌림 대기·사다리

- **질문:** 돌파 즉시 참여가 큰 승자를 더 잡는지, 눌림 대기가 순수익을 개선하는지 비교해야 합니다. VI 이후·점심시간·상한가 근접 강등은 별도 조건이며, 폐지한 RR 조건을 되살리는 시험과 섞지 않습니다.

- **현재 코드·데이터:** 1.4.0 패키지는 `breakout_immediate`와 `retest_queue`를 기회 이름으로 선언하지만, 이름이 두 실행 정책의 존재를 보증하지는 않습니다. 실제 진입에는 추격 상한과 DAY 주문이 있으며, 계획된 아래쪽 사다리 leg의 재무장은 최초 진입을 눌림까지 기다리는 정책과 다릅니다. [strategy.toml:166](C:/Users/ddolm/orca/stockbot-v3/strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml:166), [plan.rs:422](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/plan.rs:422), [plan.rs:3784](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/plan.rs:3784), [manage.rs:435](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/manage.rs:435)  
  기존 반사실의 `IMMEDIATE`는 다음 거래일 시가입니다. 일봉 기반이며, V4 비교에서도 장중 관리와 구조 불타기가 없습니다. 장중 즉시 진입과 재시험 대기의 답으로 쓰기 어렵습니다. [counterfactual.rs:22](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/counterfactual.rs:22), [counterfactual.rs:31](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/counterfactual.rs:31), [counterfactual.rs:70](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/counterfactual.rs:70)

- **근거가 될 증거:** 같은 후보가 같은 판단 시점에 생성됐다는 조건 아래, 즉시 주문과 대기 주문의 순 R·미체결·놓친 큰 수익·자본 점유를 비교해야 합니다. 미국은 당시 S1·호가와 파생 완료봉, 한국은 해당 장중 레인·호가·VI 기록이 필요합니다. 한국 점심시간 조건을 미국에 같은 시각으로 적용하지 않습니다.

- **사전등록 측정안:** 첫 시험은 A 현재 확인 진입, B 단일 재시험 대기입니다. B의 가격·취소·재발행·시나리오 만료 규칙을 실행 전 고정합니다. 2·3차 분할 사다리는 다음 독립 시험으로 남깁니다. 기간과 홀드아웃은 공통안이며, 주지표는 모든 공통 후보 기회의 비용 후 순 R 차이입니다. 큰 승자 포착률·미체결·부분체결을 보조 지표로 공개합니다. 점심시간과 상한가 근접 강등을 시험하면 각각 별도 변경 축으로 등록합니다.

- **위험·함정:** 나중에 눌림이 나온 종목만 선택하면 미래 정보를 사용합니다. 가격 접촉을 체결로 보는 것, 체결 거래만 비교하는 것, 대기 중 무효화·자본 예약을 생략하는 것도 대기를 유리하게 만듭니다. 기존 짧은 연구의 T4 체결률은 이러한 경제성 비교를 대체하지 못합니다. [검색식 연구 체결 규칙:132](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-04-scan-setups/README.md:132)

- **선행 조건:** 1.4.0 Shadow 기준선, 장중 체결 정밀도, 비교 실행과 공유자본 분기가 필요합니다. 현재 VI 보호 경계는 비교에서도 유지합니다. 더 긴 “VI 최근” 강등은 별도 정의와 증거가 필요합니다. [vi.rs:8](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/vi.rs:8)

- **우선순위 제안:** **높음.** 진입 여부와 가격이 큰 수익 포착에 직접 영향을 줍니다.

## §8 F — 미국 8-K 악재 공시의 보호 청산

- **질문:** 어떤 8-K 사건을 언제 인지해 보호 청산할지입니다. 문서의 “청산에만 사용” 안과 90일 신규 진입 차단은 서로 다른 coverage 계약입니다.

- **현재 코드·데이터:** 현재 러너 공시 규칙은 DART 기반 한국 규칙이며, 미국은 `NotApplicable`입니다. “악재 없음” 판정이 아닙니다. [disclosure.rs:35](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/disclosure.rs:35)  
  SEC provider는 item 코드·접수 시각·수신 시각·정정 연결을 저장하고 CIK 기반 식별을 우선합니다. 현재 티커로 처리하는 대체 경로에는 과거 식별 위험이 명시돼 있습니다. [sec_events.py:239](C:/Users/ddolm/orca/stockbot-v3/python/stockbot_io/providers/us/sec_events.py:239), [sec_events.py:270](C:/Users/ddolm/orca/stockbot-v3/python/stockbot_io/providers/us/sec_events.py:270)  
  확인한 **2026년 미국 CURRENT 이벤트 파일 9,772행에는 `FILING_8K`가 없었습니다.** 이는 해당 연도·세대의 직접 조회 결과이며, 모든 경로에 SEC 자료가 없다는 주장은 아닙니다. [2026 이벤트 manifest:3](C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical/events/market=US/period=2026/_manifests/gen-0000000011.json:3)

- **근거가 될 증거:** SEC 공식 양식에서 1.03은 파산·관리 절차, 4.02는 과거 재무제표·감사 등의 신뢰 철회입니다. **3.01에는 정상적인 상장 거래소 이전도 포함**됩니다. 코드 번호만으로 악재를 확정하면 오청산 위험이 있습니다. [SEC Form 8-K](https://www.sec.gov/files/form8-k.pdf) 실제 ET의 2026년 9월 공시는 3.01 아래 NYSE에서 TXSE로의 이전을 설명합니다. [ET 원 공시](https://www.sec.gov/Archives/edgar/data/1276187/000127618726000044/et-20260903.htm)  
  따라서 사건 분류 정확도와, 실제 인지 이후 청산 가능한 가격의 경제성을 따로 측정해야 합니다.

- **사전등록 측정안:** 먼저 1.03·4.02·3.01 세부 사유를 구분하는 관측 전용 분류를 등록합니다. 확보 가능한 2024~2026년 원문은 개발 자료로 두고, 미열람 문서와 이후 24개월 사건을 별도 홀드아웃으로 잠그는 안입니다. 정상 이전 문서를 포함한 오탐률과 정밀도 신뢰구간을 공개합니다. 제안 분류 합격선은 정밀도 95% 신뢰하한 0.95 이상이며, 부족하면 미판정입니다. 경제성은 실제 보유 노출 사건에서 현행 관리와 공시 청산의 비용 후 순 R·큰 손실 차이를 비교합니다. 희귀 보호 사건의 정책 결정은 수익 유의성과 별개로 대표님 판단에 남깁니다.

- **위험·함정:** 사건 발생일과 SEC 접수일 혼동, 장 마감 후 공시를 당일 종가 청산으로 처리하는 누설, 백필 수신을 과거 실시간 수신처럼 꾸미는 문제가 있습니다. 미국 실제 보호 매도와 Shadow 체결의 갭·미체결 차이도 반영해야 합니다. 작은 보유 종목 폴링의 침묵은 90일간 악재가 없었다는 증거가 아닙니다. [MEA.md:133](C:/Users/ddolm/orca/stockbot-v3/plan/MEA.md:133), [disclosure.rs:28](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/disclosure.rs:28)

- **선행 조건:** 실제 SEC 원문·수집 coverage, 최초 수신 시각, CIK·증권 연결, 세부 사건 분류와 미국 보호 매도 체결 재현이 필요합니다.

- **우선순위 제안:** **높음.** 큰 손실 방지와 정상 기업의 오청산 방지가 모두 수익 보존에 중요합니다.

## §11 B — 손절 원천을 존 엔진으로 변경

- **질문:** 기존 무효화선 대신 존 엔진의 지지 박스를 사용하면 유효한 진입과 큰 추세의 순수익이 늘어나는지가 질문입니다. 손절 원천, 아래쪽 추가 진입, 트랜치 비율, 종목별 스케일은 각각 다른 변경입니다.

- **현재 코드·데이터:** 결정 문서는 1.3.0을 기준으로 쓰였지만, 1.4.0도 `SWING_SCENARIO_FACTORY_V2`와 손절 쿠션 0.5 ATR·폭 상한 8%를 유지합니다. [strategy.toml:167](C:/Users/ddolm/orca/stockbot-v3/strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml:167), [strategy.toml:220](C:/Users/ddolm/orca/stockbot-v3/strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml:220)  
  존 엔진은 확정 후 생성되는 박스, 시점별 상태, 최근접 지지 순서를 정의합니다. 강도는 표시용이며 매매 점수나 손절 입력이 아니라고 명시합니다. [zones.rs:13](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/structure/zones.rs:13), [zones.rs:35](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/structure/zones.rs:35), [zones.rs:66](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/structure/zones.rs:66)  
  기존 관리 연구는 다른 초기 손절을 사용했고 약 75%가 폭 상한에 걸렸으며, C·C2 구조안은 앞선 결과를 본 뒤 추가됐습니다. 존 엔진 손절의 독립 검증이 아닙니다. [관리 연구:164](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-06-acc-factor-search/README.md:164), [관리 연구:177](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-06-acc-factor-search/README.md:177)

- **근거가 될 증거:** 같은 발견 후보에서 현재 X와 당시 유효한 최근접 존 기반 X를 비교합니다. 구조 부재·폭 초과·시나리오 생성·수량·손절·큰 수익 포착을 이어서 봐야 합니다. 존 접촉 후 반등률만으로 전략 순수익을 판단할 수 없습니다.

- **사전등록 측정안:** 첫 비교는 X의 원천만 바꾸고 쿠션·위험 예산·분할·관리 정책은 고정합니다. 존의 선택 순서와 유효 상태를 실행 전에 명시합니다. 표본·홀드아웃은 공통안이며, 동일 위험 예산 대비 순손익과 후보당 순 R 차이가 주지표입니다. 이후 2·3차 진입이나 트랜치 비율을 바꾸면 새 시험으로 등록합니다.

- **위험·함정:** 미래 봉으로 확정된 피벗, 현재 존의 `ACTIVE/FLIPPED` 상태와 근거를 과거에 적용하면 누설입니다. 박스 좌표가 불변이어도 상태와 근거 전체가 과거 불변인 것은 아닙니다. 넓어진 손절을 같은 수량으로 비교하면 위험 예산도 달라집니다. 표시 강도를 승자 선택 점수로 바꾸지 않습니다.

- **선행 조건:** 1.4.0 Shadow 기준선, 시점별 존 재현, 무효화선·하드 손절·수량 연결 기록과 미종료 포지션 평가 봉인이 필요합니다.

- **우선순위 제안:** **높음.** 후보 탈락·진입 수량·추세 유지에 함께 영향을 줍니다.

## §12 — 지표 발표 창을 판정하지 못할 때

- **질문:** “일정이 낡음”과 “미래 일정 범위가 끝남”에 어떤 예산 처리를 적용할지입니다. 문서의 미상 시 0.5배 권고도 별도 측정 대상이며, 불확실하다는 이유만으로 새로운 감액을 채택하지 않습니다.

- **현재 코드·데이터:** 커널은 8일 신선도와 필수 지표의 미래 coverage를 검사하고, 낡음과 범위 결손을 구분합니다. 현행 planner는 발표 창 활성 때 0.5배, 비활성·미판정 때 1배이며 미판정 사유를 기록합니다. [macro_window.rs:47](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/macro_window.rs:47), [macro_window.rs:99](C:/Users/ddolm/orca/stockbot-v3/rust/stock-data/src/macro_window.rs:99), [plan.rs:916](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/plan.rs:916)

- **근거가 될 증거:** 실제 미판정 시간과 후보 노출을 원인별로 측정하고, 감액이 놓친 큰 수익과 절약한 손실을 비용 후 비교해야 합니다. 수집 코드 존재와 예약작업 실제 실행도 구분합니다.

- **사전등록 측정안:** 활성 창의 기존 값은 고정하고, 미판정 중 `stale`만 0.5배로 바꾸는 한 안을 현행과 비교합니다. 공통 기간·홀드아웃·순 R 판정을 사용하되 영향받은 사례가 부족하면 미결정입니다. 인위적 수집 장애 시험은 정확성 검증으로만 사용하며 수익 증거에 섞지 않습니다.

- **위험·함정:** 현재 확인한 공식 일정으로 과거의 일정 결손을 메우면 미래 정보를 사용합니다. 낡음과 연말 범위 공백을 합치거나, 작은 위험 감소만 보고 큰 승자 손실을 누락하면 감액을 과대평가합니다.

- **선행 조건:** 일정 수신·판본·결손 사유 이력과 실제 수집 실행 증거가 필요합니다.

- **우선순위 제안:** **중간.** 예산에 직접 영향을 주지만 먼저 실제 미판정 노출 규모를 알아야 합니다.

## §13 — 2027 거래일 달력

- **질문:** 잠정 시각표를 공식 공지와 어떻게 대조하고 배포까지 확인할지가 현재 질문입니다.

- **현재 코드·데이터:** 결정 문서의 “2027 행 없음”은 현재와 다릅니다. `2027-01-04` 잠정 `[U]` 행이 이미 있고, 공식 KRX 공지 후 교체하도록 명시돼 있습니다. 파일 존재는 공식 확정이나 운영 배포 증거가 아닙니다. [kr_special_sessions.v1.json:77](C:/Users/ddolm/orca/stockbot-v3/python/stockbot_io/normalize/kr_special_sessions.v1.json:77), [같은 파일:91](C:/Users/ddolm/orca/stockbot-v3/python/stockbot_io/normalize/kr_special_sessions.v1.json:91)

- **근거가 될 증거:** KRX 원 공지의 정규장·단일가·장전후 시각과 휴장일, 생성 달력의 판본, 배포 설정 지문이 필요합니다. 2027 공식 공지의 현재 발표 여부는 이번 조사에서 외부 확인하지 않았으므로 `[U]`입니다.

- **사전등록 측정안:** 공식 공지 확보 후 전체 세션 경계를 대조하고, 첫 특별 세션의 Shadow 관측까지 확인합니다. 합격선은 경계 불일치·잘못된 완료봉 인정 0건입니다. 공식 확정 전에는 잠정 표시를 유지합니다. 홀드아웃은 실제 첫 세션이며 수익 가설이나 다중검정 대상은 아닙니다. 기한은 연말 이전으로 둡니다.

- **위험·함정:** 전년도 시각을 공식 사실로 표시하거나 정규장 개장만 맞추고 다른 경계를 추정하면 장중·완료봉 판단이 틀릴 수 있습니다.

- **선행 조건:** 공식 공지와 실제 배포 달력 확인입니다.

- **우선순위 제안:** **낮음, 기한 관리 필요.** 직접 수익 가설은 아니지만 잘못된 세션 판단을 막는 기반입니다.

## §14 G — 두 번째 시세 키·VACUUM·영수증 7일

- **질문:** 호출 포화가 실제 수익 기회를 막는지, 압축의 실익과 영수증 보존 기간의 복구 계약이 무엇인지입니다. 세 질문을 묶어 승인할 이유는 없습니다.

- **현재 코드·데이터:** REST는 프로세스별 속도 제한이며 공유 예산은 없습니다. 한도 거절 시 30초 동안 속도를 절반으로 줄입니다. 주석의 KIS 총 한도는 이번 외부 검증이 없어 `[U]`입니다. [rest.rs:22](C:/Users/ddolm/orca/stockbot-v3/rust/stock-stream/src/rest.rs:22), [rest.rs:50](C:/Users/ddolm/orca/stockbot-v3/rust/stock-stream/src/rest.rs:50)  
  확인된 outbox와 재전송 영수증 보존은 7일이며, 영수증 삭제와 체결 진실 보존은 구분돼 있습니다. 과거 리허설 크기는 현재 운영 DB 크기가 아닙니다. [durable.rs:28](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/service/durable.rs:28)

- **근거가 될 증거:** 호출 거절·자료 신선도·보류된 후보를 같은 시각으로 연결해야 추가 키의 가치를 알 수 있습니다. 압축은 실제 확보 용량·중단 시간·복원 검증, 보존은 지연 재연결과 watermark·중복 처리 증거가 결정합니다.

- **사전등록 측정안:** 키는 Shadow 첫 10세션의 개장·수집 작업 중첩을 관찰하고, 이후 10세션을 일정 검증 구간으로 둡니다. 키 추가 시험은 별도 승인 후 실시하며, 포화로 놓친 기회의 비용 후 성과와 지연을 비교합니다. 압축·7일 보존은 승인된 격리 복구 시험에서 무결성·중복 효과·미확인 송신 유실 0건을 합격선으로 둡니다. 정확성 시험에는 수익 다중검정을 적용하지 않으며, 호출 배치 변형을 고르면 탐색 수를 기록합니다.

- **위험·함정:** 예상 호출률을 실제 포화로 단정하거나 과거 DB 크기로 현재 확보 용량을 주장하면 안 됩니다. 미확인 송신을 나이만으로 지우는 방식은 보존 계약과 다릅니다.

- **선행 조건:** 실제 Shadow 계측이 먼저이며 키·압축·삭제 실행은 각각 명시 권한이 필요합니다.

- **우선순위 제안:** **낮음.** 실제 포화나 복구 병목이 드러나면 우선순위를 높일 근거가 생깁니다.

## §15 M — 호가 스프레드 기준

- **질문:** 중간가 기준 50bp 단일 문턱과 종목별 문턱 중 어느 쪽이 비용 후 큰 수익을 더 남기는지입니다. 호가의 시장 범위도 확인해야 합니다.

- **현재 코드·데이터:** Rust는 중간가 대비 50bp 초과를 거절하며 정확히 50bp는 통과합니다. 레거시는 대형부터 소형까지 25·30·40·50bp와 미상 25bp를 사용합니다. 둘은 같은 정책이 아닙니다. [plan.rs:407](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/plan.rs:407), [plan.rs:2282](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/plan.rs:2282), [conditions.py:65](C:/Users/ddolm/orca/stockbot-v3/stockbot/entry/activation/conditions.py:65)

- **근거가 될 증거:** 진입 직전 bid·ask·시각·원천, 거절 기회, 실제 체결 비용과 이후 큰 수익을 연결해야 합니다. 미국 호가가 통합 최우선 호가인지 특정 시장 호가인지는 확인 전 `[U]`입니다.

- **사전등록 측정안:** 현행 50bp와 레거시 tier 표 한 안만 공통 경제성 측정안으로 비교합니다. 당시 시총·tier만 사용하고, 최소 50개의 정책 차이 기회를 확보하지 못하면 미결정으로 둡니다. 가격대·틱 크기별 진단은 사전 선언하며, 그 결과로 새 문턱을 고르면 새 시험입니다.

- **위험·함정:** 매수가에 이미 포함된 스프레드를 비용으로 다시 차감하는 이중 계산, 낡은 호가, 현재 시총의 소급 적용이 있습니다. 더 좁은 문턱이 더 높은 순수익을 보장하지 않습니다.

- **선행 조건:** 호가 coverage·신선도·시장 범위와 거절 원장, 실제 체결 비용이 필요합니다.

- **우선순위 제안:** **중간.** 진입 기회와 비용에 직접 영향을 주며, Shadow에서 비교 대상 수집이 비교적 명확합니다.

## §16 O — KOSDAQ 지수 수집과 보드별 기준지수

- **질문:** KOSDAQ 자료를 정식 시계열로 확보하는 일과, KOSDAQ 종목에 별도 레짐·변동성 기준을 적용하는 일을 구분해야 합니다.

- **현재 코드·데이터:** 현재 한국 기준은 KOSPI입니다. 변동성 배수는 1.0~1.5 범위로 제한돼 있습니다. [regime_basis.rs:7](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/regime_basis.rs:7)  
  “KOSDAQ OHLC가 없다”는 서술은 확인 범위에서 맞지 않습니다. `data/state/kosdaq_index_history.json`에는 OHLC 배열과 원천 표시가 있고, 비결측 날짜 키 307개를 확인했습니다. 다만 해당 캐시는 행별 가용 시각·완료 여부·canonical 소비를 증명하지 않습니다. [kosdaq_index_history.json:3](C:/Users/ddolm/orca/stockbot-v3/data/state/kosdaq_index_history.json:3)

- **근거가 될 증거:** 캐시·provider·canonical 봉의 날짜·OHLC·완료 시각을 대조하고, 당시 보드 소속과 긴 지수 이력을 확보해야 합니다. 지수와 종목의 상관이 높다는 사실은 매매 배수 개선의 증거가 아닙니다.

- **사전등록 측정안:** 먼저 가중 0 자료 검증을 하고, 별도 시험에서 KOSDAQ 종목의 기준지수만 바꿉니다. 기간·홀드아웃·순 R 판정은 공통안이며, 최소 200 완료봉과 변동성 목표 산출에 필요한 역사 깊이를 별도 요구합니다. 수집 정확성과 매매 경제성을 따로 판정합니다.

- **위험·함정:** 오늘의 보드 구분을 과거에 쓰는 것, 현재 진행 중인 지수 봉을 완료봉으로 쓰는 것, 현재 받은 캐시를 과거 실시간 자료로 취급하는 문제가 있습니다.

- **선행 조건:** 정식 봉·가용 시각·보드 이력·기준지수 계약이 필요합니다.

- **우선순위 제안:** **중간.** 한국 후보의 시장 맥락을 개선할 수 있지만 순수익 효과는 아직 미측정입니다.

## §17 H — 구조 본절·트레일의 변조

- **질문:** 구조 관리 안에서 성향 입력이나 비용 정의를 바꾸면 순수익이 개선되는지입니다. 대표님이 폐지한 고정 익절·보유 시간 청산은 재도입 후보에서 제외합니다.

- **현재 코드·데이터:** 1.4.0은 구조 관리와 손절선 상향만 허용합니다. 다만 본절 비용은 30bp로 선언하고 관리 코드도 그 값을 사용합니다. 정본은 미국 왕복 비용이 거래마다 달라진다고 명시합니다. 따라서 현재 본절선이 비용 후 손익분기 가격이라는 보장은 없습니다. [strategy.toml:207](C:/Users/ddolm/orca/stockbot-v3/strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml:207), [strategy.toml:230](C:/Users/ddolm/orca/stockbot-v3/strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml:230), [manage.rs:1842](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/manage.rs:1842), [STRATEGY.md:457](C:/Users/ddolm/orca/stockbot-v3/STRATEGY.md:457)  
  기존 54개 익절 시험은 채택 기준을 넘긴 안이 없다고 기록하지만, 미국 표본의 생존 편향도 명시합니다. 모든 미래 관리안의 불가능성을 증명한 결과는 아닙니다. [관리 연구:185](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-06-acc-factor-search/README.md:185), [관리 연구:207](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-06-acc-factor-search/README.md:207)

- **근거가 될 증거:** 실제 수량·체결 유형·분할매도 비용에 따른 손익분기 가격과 현재 본절선의 차이를 먼저 재야 합니다. 성향 변조는 유효한 입력의 추가 설명력이 확인된 뒤 별도 가설로 둡니다.

- **사전등록 측정안:** 첫 시험은 현재 30bp와 거래별 비용 기반 본절의 한 축 비교입니다. 공통 기간·홀드아웃에서 순 R 차이, 본절 청산의 실제 순손실, 이후 큰 추세 포착을 비교합니다. 비용 계산 정확성의 합격과 수익 개선의 합격을 구분합니다. 성향 배수를 추가하면 새 시험입니다.

- **위험·함정:** 본절을 높이면 비용은 회수해도 큰 승자를 일찍 놓칠 수 있습니다. 레거시의 여러 변조값을 동시에 복원하거나 SL을 낮추는 시험으로 확대하면 원 질문과 달라집니다.

- **선행 조건:** 1.4.0 Shadow 비용·부분체결 원장과 본절 발동 표본이 필요합니다.

- **우선순위 제안:** **중간.** 비교 축이 명확하고 순손익과 정책 명칭의 정합성을 확인할 수 있습니다.

## §18 I — ⑥.6 재시나리오

- **질문:** 기존 구조 트레일·불타기에 없는 어떤 행동을 재시나리오가 추가할지부터 정의해야 합니다.

- **현재 코드·데이터:** Rust는 트리거·입력·임계·효과가 정의되지 않았으므로 `RESCENARIO_NOT_READY`를 유지합니다. 과거 Python 목표 상향 규칙이 채택된 것으로 취급하지 않습니다. S04 목표가는 `NONE`입니다. [policies/mod.rs:115](C:/Users/ddolm/orca/stockbot-v3/rust/stock-position/src/policies/mod.rs:115), [strategy.toml:172](C:/Users/ddolm/orca/stockbot-v3/strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml:172)

- **근거가 될 증거:** 새 구조 정보가 기존 관리 판단과 얼마나 중복되는지, 추가 행동이 있다면 그 행동의 비용 후 효과가 무엇인지가 필요합니다. 설명이 바뀌었다는 사실만으로 수익 개선을 주장할 수 없습니다.

- **사전등록 측정안:** 먼저 신규 확정 구조 발생 시 관측 전용 시나리오 개정 기록을 첫 60세션에 수집하고 다음 60세션에서 중복률·재현성을 검증합니다. 합격선은 미래 정보·기존 무효 시나리오 부활·동결 X 변경 0건입니다. 매매 효과가 정의되기 전 경제성 판정은 `NOT_READY`입니다. 행동이 정의되면 공통 경제성 측정안으로 새 trial을 등록합니다.

- **위험·함정:** 손실 포지션을 새 설명으로 정당화하거나 기존 무효화를 취소하는 것, 새로운 목표가를 만들어 고정 익절을 되살리는 문제가 있습니다.

- **선행 조건:** 대표님이 판단할 수 있는 구체적 트리거·효과 계약과 실제 보유 표본이 필요합니다.

- **우선순위 제안:** **낮음.** 현재는 증분 행동이 정의되지 않아 수익 가설을 시험할 수 없습니다.

## §19 Q — 호재 공시 가중

- **질문:** 어떤 규칙 기반 공시 사건이 기존 선정 조건을 넘어 추가 정보를 주며, 그 정보를 점수·가중에 반영할 가치가 있는지입니다.

- **현재 코드·데이터:** 현재 관리 입력에서 호재 공시 값은 비어 있으며, DART 촉매는 검증 전 기여 0으로 남습니다. 수집·관측부터 하고 반영은 검증 뒤라는 방향도 기록돼 있습니다. [manage.rs:6497](C:/Users/ddolm/orca/stockbot-v3/rust/stock-host/src/composition/manage.rs:6497), [공개 자료 연구:3](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-03-open-data/README.md:3)

- **근거가 될 증거:** 승인·실행·완료처럼 다른 사건을 분리하고, 당시 공시와 기업 식별·수신 시각을 보존해야 합니다. 가격·섹터·시총·직전 상승을 통제한 뒤 추가 정보가 남는지 확인합니다. “호재 공시가 있었음”과 “없었음”을 비교하려면 부재를 말할 수 있는 수집 coverage가 필요합니다.

- **사전등록 측정안:** 첫 사건 유형 하나를 고정해 가중 0으로 관측합니다. 첫 60세션 개발·다음 60세션 검증에서 5·21세션 후 분포를 진단하되 이는 청산 규칙이 아닙니다. 실제 점수 또는 배수 변경의 크기와 소비 위치를 정의한 뒤 공통 경제성 측정안으로 비교합니다. 여러 공시 유형 중 좋은 것만 고르면 전체 탐색 수를 기록합니다.

- **위험·함정:** 날짜만 있는 공시의 당일 사용, 정정·완료 공시의 소급 반영, 상승 후 발표되는 공시의 인과 해석, 일부 수집을 전체 공시 coverage로 취급하는 문제가 있습니다. LLM 설명을 선정·사이징 권한으로 확장하지 않습니다.

- **선행 조건:** 규칙 기반 사건 분류, 실제 원장 coverage와 시각, 과거 기업 식별, 가중이 바꾸는 행동의 명세가 필요합니다.

- **우선순위 제안:** **중간.** 좋은 이름을 고르는 목표에 맞지만 생산·소비·경제성 연결이 아직 필요합니다.

## §20 R — 연구용 통계 모듈 유지·이관

- **질문:** 어떤 통계 기능이 실제 연구 인수에 필요하며, 이동이나 대체가 수학적 의미와 계보를 보존하는지입니다. 파일 존재나 언어 통일은 수익 증거가 아닙니다.

- **현재 코드·데이터:** 가드 테스트는 12개 모듈의 import와 핵심 함수 존재를 검사합니다. 수학적 정확성을 증명하는 검사는 아닙니다. [test_measurement_substrate_present.py:34](C:/Users/ddolm/orca/stockbot-v3/tests/unit/test_measurement_substrate_present.py:34) DSR·PBO Python 구현은 측정용이며 Sharpe 관측 주기를 맞추도록 명시합니다. 실제 PBO 인수에는 전체 구성×fold 행렬이 필요합니다. [overfitting.py:1](C:/Users/ddolm/orca/stockbot-v3/stockbot/learning/overfitting.py:1), [overfitting.py:30](C:/Users/ddolm/orca/stockbot-v3/stockbot/learning/overfitting.py:30), [MEA.md:152](C:/Users/ddolm/orca/stockbot-v3/plan/MEA.md:152) 결정 문서도 다중검정·층화·리스크 지표 등의 Rust 구현 존재를 구분합니다. [결정 문서:383](C:/Users/ddolm/orca/stockbot-v3/docs/research/2026-10-05-owner-decisions.md:383)

- **근거가 될 증거:** 실제 소비자와 입력 단위, 독립 계산 가능한 기대값, 결손·상관·동률 처리, 실패한 구성까지 포함한 행렬이 필요합니다. Rust와 Python이 같은 답을 내는 것만으로 둘의 공통 오류를 배제할 수 없습니다.

- **사전등록 측정안:** 이동·대체 대상 기능만 기존 fixture와 독립 기대값으로 대조합니다. 실행 전 절대·상대 허용 오차를 각각 `1e-8`로 고정하는 안이며, 값뿐 아니라 예외·결손 결과도 일치해야 합니다. 무작위 영가설·상관 표본은 고정 seed의 개발·미사용 검증 묶음으로 나눕니다. 통계 함수 검증에는 순 R 개선 합격선을 적용하지 않고, 실제 전략 trial의 순 R·탐색 수·DSR/PBO 계보가 보존되는지를 확인합니다.

- **위험·함정:** 연율·관측 주기 혼용, 실패 구성 삭제, 중복 거래를 독립 표본으로 세는 것, 계산 불가 PBO를 0으로 표시하는 문제가 있습니다. import 성공을 검증 완료로 보고해서도 안 됩니다.

- **선행 조건:** 실제 연구 소비 경로와 구성×fold 자료가 필요합니다. 성능 때문에 이관한다면 실행시간·메모리를 먼저 측정해야 합니다.

- **우선순위 제안:** **낮음, 공통 기반으로 필요.** 직접 수익을 만드는 항목은 아니지만 다른 연구의 오판을 막습니다.

## 착수 순서 제안

아래는 수익 영향과 준비도를 함께 고려한 조사 착수 순서입니다. 어느 선택도 채택 결정은 아닙니다.

1. **§3 미국 검색식 적용 범위·달러 문턱:** 선정 범위에 직접 영향을 주며 미판정 원인과 비교 축이 명확합니다.
2. **§7 즉시 진입 대 눌림 대기:** 큰 승자를 놓치는 비용을 직접 측정할 수 있습니다. 장중 자료와 체결 재현이 관건입니다.
3. **§11 존 엔진 손절:** 구조 부재·폭 초과·수량·추세 유지에 영향이 큽니다. 1.4.0 기준선 수집과 함께 원인 분포부터 시작합니다.
4. **§8 8-K 사건 분류·청산:** 원문·coverage 확보와 정상 거래소 이전 오탐 검증부터 착수합니다. 희귀 보유 노출의 경제성 관측은 오래 걸릴 수 있습니다.
5. **§15 스프레드 기준:** 현행과 대안이 구체적이며 Shadow 거절 기회로 비교 모집단을 만들기 쉽습니다.

파일·운영상태 변경과 임시 산출물 생성은 없었습니다. 정리 대상과 확보 용량은 0입니다.

RESEARCH COMPLETE.
