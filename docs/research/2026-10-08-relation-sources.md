# 공급사·고객·사업부문 관계 원천 조사 (2026-10-08)

대표님 지시(2026-10-08): "원천 없는 것들도 조사해서 박을 수 있는 거는 박아놔 — 공급사·고객 관계도 공시 보면 나올 수 있고". 대상 = 흐름 지도(`plan/UI.md` §5.7.1, 계약 §21.3)와 관계망의 계약 공백 G(SUPPLY_CHAIN·CUSTOMER·THEME)와 F(사업부문 매출 구성). 목표는 스캔·숨은 종목 탐색·이후 예측 모델이 함께 읽는 생산자 하나다.

이 문서는 조사·측정·제안이다. 코드·lake·설정은 바꾸지 않았다. 표시: [U] = 확인 못 함.

## 0. 결론 먼저

1. **미장 고객·공급 관계는 이미 lake 에 있다. 화면이 안 읽을 뿐이다.** `data/lake/canonical/relations/source=sampoq_sc` 에 `relations.v1` CUSTOMER 10,298행·SUPPLIER 5,808행(합 16,106, 전부 `DEGRADED`)이 커밋돼 있다(2026-10-03 수집, `python/stockbot_io/providers/us/relations_sources.py:22-29`). 그런데 지도는 `SUPPLY_CHAIN`·`CUSTOMER` 를 원천 확인 없이 `NO_PRODUCER` 로 고정해 둔다(`rust/stock-host/src/surface_http/atlas.rs:1566-1582`). 미장 유니버스(2026-10-06 판본 2,549종목)에서 **992종목이 제출자, 1,441종목이 양쪽 어디든 등장하고, 유니버스↔유니버스 간선은 1,804개**다. 그래서 첫 작업은 추출기를 새로 만드는 일이 아니다. **기존 `relations.v1` 을 지도에 투영하는 일**이다.
2. **Sampoq 간선은 백테스트에 못 쓴다.** 전 행의 `available_at` = 2026-10-03 11:30(수집 순간)이다. 제출일에서 가용까지 중앙값 213일, 90% 254일 걸렸다. 제출자마다 최신 10-K 하나뿐(접수번호 2,641 ≈ 제출자 2,643)이라 과거 이력도 없다. 원천 쪽 언어 모델 추출이라 잡음도 확인된다(§2.3). 그래서 표시·관측 전용으로만 쓴다.
3. **미장 사업부문 매출 구성은 개별 XBRL 을 파싱할 필요 없이 SEC FSN 일괄 자료로 된다.** companyfacts/frames 에는 차원(axis=member) 사실이 없다(실측, §2.2). 대신 Financial Statement **Notes** Data Sets 는 `DIM` 표(`segments` = "axis=member;" 문자열)와 주석 사실을 함께 준다(SEC readme `aqfsn_1.pdf` §5.3). 저장소의 FSN 주소는 **틀렸다**(`sec_fsds.py:47` → 404). 현재 주소는 `…/financial-statement-notes-data-sets/<YYYY>_<MM>_notes.zip` 이다. 표본 29건 중 **14건이 부문 2개 이상의 매출 구성**을 XBRL 로 낸다.
4. **국장은 쓸 만한 캐시가 없지만 공시에는 있다.** 30종목 표본(금융 3 제외 27 표준 서식)에서 이름이 밝혀진 거래상대가 **17/30**(표 머리가 "매출처/매입처"로 명시된 것만 세면 12/30), 이름 있는 고객 10~11, 이름 있는 공급사 11이었다. 고객표를 "A사·S사·Customer1"로 익명 처리한 곳은 4곳이다. 제품·부문별 매출 비중 표는 **24/30**에 있다. 이름은 대개 정형 표에 있고, 일부는 산문(판매경로·수주 표의 발주처)에 있다.
5. **THEME 는 공시 원천이 없다.** Wikidata 에도 고객·공급 속성은 없다(§3). 정직한 THEME 생산자 후보는 "대표님이 선언한 테마 ← 공시의 제품·부문명" 대응표 하나뿐이다. 그 전까지는 `NO_PRODUCER` 를 유지한다.

## 1. 저장소에 이미 있는 것 (읽기 전용 확인)

- `relations.v1` 스키마·폐쇄 어휘: `CUSTOMER|SUPPLIER|PARTNER|COMPETITOR|STAKE|OTHER`, 방향 = src→dst. 원천 표기는 `source_relation_kind` 에 원문 그대로 둔다. "어댑터에서 일곱 번째 라벨을 만들지 않는다"(`rust/stock-domain/src/canonical.rs:293-315`, `rust/stock-domain/src/arrow_schema.rs:351-373`). 노드는 원천 식별자(`cik:`·`gvkey:`·`name:`)이고, `*_instrument_id` 는 마스터가 판정했을 때만 채운다.
- lake 의 `relations` 원천: `hp_tnic3`(COMPETITOR 666,050 · gvkey 크로스워크 0이라 미판정), `hp_vtnic10`(OTHER 127,732 · 미판정), `krx_index`(지수 구성 351), `sampoq_sc`(위 16,106), `sec_nport`. 디렉터리 216 MB.
- 정규화기 `python/stockbot_io/normalize/relations.py:121` 은 `availability_policy` 를 `EXACT` 로 고정한다. DART 처럼 접수 **날짜**만 있는 원천은 `NEXT_SESSION` 정책이 필요하다(DAT-11 규칙, `plan/DAT.md:14`). 작은 계약 변경이다.
- 커밋 경로: Python provider·정규화 → `stockcore.lake_commit_rows`(Rust `stock-lake` 검증·세대 커밋, `python/stockbot_io/jobs/_open_commit.py:366-368`).
- 국장 DART 캐시(`data/lake/analysis/provider_cache/source=dart`):
  - `business_document` 776행은 사업의 내용 앞 **5문장**만 담는다(`stockbot/markets/kr/sources/dart_business_report.py:100` `max_sentences=5`).
  - `structured` 17,188행은 `bsnSp`·`ctrcvsBgrq`·`dfOcr`·`dsRsOcr`·감사의견뿐이고, 고객·부문은 없다.
  - `business_report` 는 회사→최신 사업보고서 접수번호 3,984행이다(유니버스 KOSPI+KOSDAQ 5,436 중 1,564종목).
- 공시 원문 저장소 `filing_documents.v1`(`rust/stock-lake/src/analysis_schema.rs:504`, `data/lake/analysis/filing_documents/market=KR` 409 MB): KR 문서 7,231건, 그중 사업보고서는 **39건**이다. 그 39건 중 22건에 "매출처/매입처" 문구가 있다(원문 전체 저장, 중앙값 2.2M자). 원문 보관 그릇은 이미 있고 사업보고서만 거의 비어 있다.
- `data/observe/sec_documents.sqlite3`(45,843 URL)는 Form 4·8-K·6-K 위주다. 10-K 본문 재사용 대상이 아니다.
- `data/observe/supply-chain/` 은 소프트웨어 의존성 해시다(`plan/UI.md:2009`). 사업 관계가 아니다.
- 계획 문서: DAT-19~21(관계 그래프·테마, `plan/DAT.md:167`), DAT-24 ⑥(TNIC·Sampoq 채택 후보, `plan/DAT.md:171`), THEME 태그 원천 없음(`plan/DAT.md:177`). 2026-10-03 오픈데이터 조사는 Sampoq 를 "AI 추출, 정확도 미검증"으로 기록했다(`docs/research/2026-10-03-open-data/README.md:49`).

## 2. 미장 (SEC)

### 2.1 Sampoq 실측 (lake, 읽기 전용)

미장 유니버스 `data/state/us_universe/US_LIQUIDITY_FLOOR@2026-10-06.json` 2,549종목을 symbol master(`market=US/period=2026` gen-6)로 2,547종목에 맞췄다.

- 제출자(src)로 등장 992종목. 그중 고객 간선이 있는 799, 공급 간선이 있는 625.
- 거래상대(dst)로 판정돼 등장 712종목. 어느 쪽이든 1,441종목.
- 유니버스 제출자의 간선 6,653개 중 거래상대가 상장 종목으로 판정된 비율은 28%다. 나머지는 이름만 있는 노드다(비상장·해외·정부 등).
- 유니버스↔유니버스 간선 1,804개(지도에 바로 그릴 수 있는 선).
- 30종목 무작위 표본(seed 20261008): 제출자 쪽 9/30, 어느 쪽이든 15/30.
- 제출자 최신 제출 연도: 2026 928 · 2025 64.

### 2.2 XBRL 실측 (공개 GET, `SEC_USER_AGENT` 사용, 간격 0.25초)

- **companyfacts/companyconcept 에는 차원이 없다.** ISRG 최신 10-K instance 에는 `ConcentrationRiskPercentage1` 사실이 14개 있는데(아래 표본, 집중도 사실은 기준·유형 축이 붙은 차원 사실), `companyconcept/CIK0001035267/us-gaap/ConcentrationRiskPercentage1` 은 404였다. 제출물에 있는 사실을 API 가 하나도 돌려주지 않은 것이다. NVDA 같은 개념도 404였지만, NVDA instance 는 열어 보지 않았으므로 근거로 쓰지 않는다. 매출 개념(NVDA)의 사실 키도 `accn·end·filed·form·fp·frame·fy·start·val` 뿐이고 축·멤버 칸이 없다. SEC API 안내(https://www.sec.gov/search-filings/edgar-application-programming-interfaces)에는 차원을 뺀다는 명시 문구가 없다. 그래서 위 판단은 실측 근거다.
- **FSN 은 차원을 준다.** readme(https://www.sec.gov/files/aqfsn_1.pdf §5.3)에 따르면 `DIM.segments` = "Concatenation of tag names representing the axis and members", 형식은 `{axis}={member};`(축 이름 끝 "Axis"·멤버 끝 "Member" 를 잘라 냄), `NUM` 키 = adsh·tag·version·ddate·qtrs·uom·dimh·iprx 이고, 주석 사실을 포함한다. 현재 목록 페이지(https://www.sec.gov/data-research/sec-markets-data/financial-statement-notes-data-sets)의 실제 주소는 `/files/dera/data/financial-statement-notes-data-sets/2026_09_notes.zip` 이다. HEAD 결과: 2026_09 = 56 MB(Last-Modified 2026-10-07), 2026_03 = 308 MB(10-K 시즌). 저장소의 `financial-statement-and-notes-data-sets` 주소는 404다(`python/stockbot_io/providers/us/sec_fsds.py:47`). 지금 FSDS 경로는 차원 사실을 버린다(`sec_fsds.py:240`). 가용 시각은 `sub.accepted`(EDGAR 접수 순간, `sec_fsds.py:9`)라 PIT 가 정확하다.
- 30종목 표본(위 Sampoq 표본과 같음) 최신 연간 보고서: 10-K 21 · 20-F 5 · 40-F 3 · 연간 보고서 없음 1(REAX). 제출물 폴더의 `<primary>_htm.xml`(EDGAR 가 iXBRL 에서 뽑은 instance, FilingSummary 의 InputFiles 에는 안 나옴) 29개를 받아 셌다.
  - **부문 매출 구성**(`StatementBusinessSegmentsAxis`/`ifrs-full:SegmentsAxis` 단독, 또는 `ConsolidationItemsAxis=OperatingSegmentsMember` 와 결합, 매출 개념 우선순위): 부문 2개 이상 **14/29**(GME·CWEN·BN·ORCL·ULS·RH·ALRM·OC·FSV·GIS·AVY·ERIC·BSX·ON), 단일 부문 태그 3, 없음 12. 없음의 대부분은 단일 부문 회사다(ISRG·KOD·INVA·IRD·SFBS 등). IFRS 제출자 중 IHG·PUK 는 우리 개념 목록 밖 이름을 써서 못 잡았다. 부문 합 ÷ 연결 매출 = 1.00 이 13건이었다. GIS 는 3.99로 나왔는데 기간 키를 끝일만 쓴 우리 표본 코드의 결함이다(제품 코드는 시작·끝을 같이 키로 써야 한다).
  - **주요 고객**(`srt:MajorCustomersAxis`): 멤버가 있는 회사 15/29. 그러나 **이름 있는 고객은 3/29뿐**이다. CWEN(PG&E·Southern California Edison), GIS(Walmart), CIFR(Foundry USA Pool). 나머지는 `CustomerOne`·`FirstCustomer`·`TenLargestCustomers`·`EntityA` 같은 익명·집계 멤버다. XBRL 만으로는 고객 이름 원천이 되지 못한다. 집중도(%)·익명 고객 수 같은 수치 원천으로 쓴다.
- 교차: GIS 는 XBRL 에 Walmart 가 이름으로 있는데 Sampoq 에는 제출자 간선이 0이다(재현율 누락). CWEN 은 XBRL 이 고객 PG&E·SCE 를 대는데 Sampoq 는 SUPPLIER "CEG; Clearway Renew" 를 낸다. 결정적 XBRL 과 텍스트 추출은 서로를 대체하지 않는다.
- 10-K 원문(Item 1·Risk Factors 고객 집중 문단)은 표본에서 따로 받지 않았다. 텍스트 쪽 재현율은 Sampoq 수치(9/30)와 위 교차 사례로만 근거를 댄다. 자체 텍스트 추출의 재현율은 [U].
- 한도: SEC 공정 이용 초당 10건 + 연락처 있는 User-Agent(`python/stockbot_io/providers/us/sec_client.py:3-4`). 이번 조사에서 보낸 GET 은 약 95건이다(submissions 30·FilingSummary 29·instance 29×2·문서·HEAD 몇 건). instance 재수신은 첫 실행에서 사본을 저장하지 않은 내 실수다.

### 2.3 Sampoq 품질 (표본에서 본 잡음)

- TROW → "Advisors; Institutions; Custodians": 역할 단어이지 회사가 아니다.
- INVA → 라이선스 파트너(Basilea 등)가 CUSTOMER 로 들어갔다.
- CWEN → "Clearway Renew" 를 SUPPLIER 로 넣었다. 관계사(특수관계)일 가능성이 높다.
- "Customer A/B" 같은 익명 이름은 0.7%뿐이다. 문제는 익명이 아니라 역할 오분류와 누락이다.
- ON → 고객 "Apple · Infineon · Intel" 10건. XBRL 은 익명 1명뿐이라 대조하지 못했다 [U].

`DEGRADED`·가중 0 이 맞다(이미 그렇게 커밋돼 있음).

## 3. 국장 (DART)

### 3.1 어디에 무엇이 있나

- 사업보고서 "II. 사업의 내용"(2020년 이후 서식, 표본 27/27에서 같은 목차): "2. 주요 제품 및 서비스"(제품·부문별 매출액·비율 표), "3. 원재료 및 생산설비"(**주요 매입처** 표: 품목·매입액·비율·매입처·특수관계), "4. 매출 및 수주상황"(**주요 매출처**·판매경로 비중·**수주 표의 발주처**). 금융회사(증권·은행지주·보험) 3/30은 다른 서식이라 이 절이 없다.
- 연결재무제표 주석 "영업부문"(K-IFRS 1108): 부문 매출이다. OpenDART 활용마당에 **"주석 일괄다운로드"**(IFRS XBRL 작성기로 낸 법인의 XBRL 주석, TSV)와 "재무제표 주요 주석 조회"(사업연도 2022~2026)가 있다(https://opendart.fss.or.kr/disclosureinfo/fnltt/xbrlnote/main.do · …/singlnote/main.do). 영업부문 주석의 포함 여부, 축 구조, 로그인 필요 여부, 파일 크기는 [U]. SEC FSN 의 국장 대응물 후보이며, 실물 한 파일을 보는 것이 국장 F의 첫 확인 항목이다.
- OpenDART API(https://opendart.fss.or.kr/guide/main.do?apiGrpCd=DS002 · DS003 실독):
  - 정기보고서 주요정보에 고객·공급·부문 항목은 없다. 관계로 쓸 수 있는 것은 **타법인 출자현황**(→ STAKE)뿐이고, 이 저장소는 아직 받지 않는다(구조화 캐시에 없음).
  - 재무정보에는 "재무제표 원본파일(XBRL)"과 "단일회사 전체 재무제표"가 있다. 공시 원문 `document.xml`(DS001)은 키가 필요하다.
  - 일 한도는 [U](이전 조사도 미확인, `docs/research/2026-10-03-open-data/README.md:69`).
- 키 없이 본 경로: `dart.fss.or.kr/dsaf001/main.do?rcpNo=` 목차 → `report/viewer.do?…&offset&length` 절 HTML. 게시된 한도는 없다 [U]. 활용마당 안내문에는 "과도한 접속 시 예고 없이 제한" 문구가 있다. 이번 조사는 1초 간격으로 약 110건이었다. 운영 수집은 이 경로가 아니라 키 있는 `document.xml` 로 해야 한다(원문 zip·`dart4.xsd` 표 구조 그대로).

### 3.2 30종목 표본 실측

표본: KOSPI+KOSDAQ 중 캐시에 최신 사업보고서 접수번호가 있는 1,564종목에서 무작위 30(seed 20261008). 캐시가 분석한 종목 위주라 표본이 그쪽으로 치우쳤다. 접수번호 27건은 2026-02~04, 3건(iM금융지주·씨젠 5월, 미래에셋생명 7월)은 늦은 제출·정정 또는 다른 서식이다.

- 이름 있는 고객 10~11:
  - KCC: 벽산·영화·현대자동차·HD현대중공업·P&G·3M·현대건설
  - 삼천리: 한국전력거래소
  - 대원전선: 현대자동차/기아
  - S-Oil: Aramco Trading Singapore 21.5%
  - 동아지질: 싱가폴 LTA 21.57%·현대건설 10.30%·코오롱글로벌 5.59%
  - CJ ENM(스튜디오 자회사 → ㈜씨제이이엔엠 25.67%)
  - 세명전기: 한국전력공사 64.7%(판매경로 비중)
  - 한전KPS: 수주 표 발주처 한국수력원자력·한국전력공사
  - 예스티: 판매경로 산문의 삼성전자·삼성디스플레이
  - 파두: 산문의 Microsoft·Meta·Apple. 표는 Customer1 로 익명이다.
  - 한전기술: 한수원·한전은 "협력" 산문이라 고객 여부가 모호하다.
- 이름 있는 공급사 11:
  - KCC: 아세아제지·금호피앤비화학
  - 삼천리: 한국가스공사 장기계약
  - 대원전선: 현대위아(유상사급)
  - GS리테일: 지에스네트웍스·CJ제일제당·대상·한성기업
  - 동아지질: 준영시멘트·프론스틸·한화
  - 파워넷: 삼화전기·케이이씨
  - 산일전기: ㈜포스코 외 A~E사
  - SNT에너지: 대우경금속 등
  - 파두: 현대그린테크
  - 온코닉: 제일약품 위탁생산
  - 금강철강: ㈜포스코 52.2%
- 둘 중 하나라도 이름 있음 **17/30**. 표 머리("매출처/매입처")가 명시된 정형 표만 세면 12/30.
- 고객표 익명 처리 4: 산일전기(A~E사, 비율 있음), 자람테크놀로지(S사·P사), 퀄리타스반도체(A), 파두(Customer1).
- 매입처를 영업기밀로 생략한 곳: 자람테크놀로지.
- 금융 3(한화투자증권·iM금융지주·미래에셋생명)은 해당 절이 없어 0이다.
- 제품·부문별 매출 비중 표("2. 주요 제품 및 서비스"): **24/30**. 금액 + 비율, 3~4개 연도, 연결/별도 구분. 예: 원익IPS 제품 86.5%·상품/용역 13.5%, 코칩 칩셀카본 72.71%·MLCC 26.29%. 키워드 휴리스틱으로 센 수이며 표 하나하나를 손으로 검증하지는 않았다.

비율이 함께 있으면 `weight`(매출 비중 bp)를 정확한 십진수로 실을 수 있다(S-Oil 21.5%, 동아지질 21.57%, 세명전기 64.7%, 금강철강 52.2%).

## 4. 그 밖의 원천

- **Wikidata**(CC0): 고객·공급 속성이 없다(속성 검색 "customer"/"supplier" → 해당 없음). 있는 것은 P452 산업·P1056 제품·P355/P749 자회사·모회사·P127 소유자·P1327 사업 파트너다. 표본 적중(종목코드 = P414 거래소 진술의 P249 한정자): 국장 7/30(산업 6·모회사 5·자회사 1·소유 1·파트너 0), 미장 19/30(산업 15·제품 9·자회사 8·소유 3·파트너 0). 진술마다 편집 이력은 있지만 진술 단위 as-of 를 재구성하는 비용이 커서 사실상 "현재" 층이다. 질의 서비스가 장애 중이라 분당 1건으로 제한돼 있었다(2026-10-08 429 응답 실측).
- **OpenCorporates**: 법인 등기·임원 위주이고 거래 관계가 없다. API 접근 조건·라이선스 현행은 [U].
- **GLEIF LEI Level 2**(직접·최종 모회사): 모자 관계 = STAKE 후보. 라이선스(CC0로 알려짐)·우리 유니버스 적중은 [U].
- **FactSet Revere·Bloomberg SPLC**: 공급망 정본이지만 유료다(기존 조사 `README.md:65`, 제외).
- **웹 검색**: 결과에 as-of 가 없고 과거 시점을 재현할 수 없다. 백테스트·러너 입력에 들어가면 룩어헤드다. 쓴다면 `source_id=web_current`, `available_at` = 조회 순간, 화면의 "현재 알려진 관계" 층에만 둔다. 공시 간선과 같은 선 종류로 섞지 않는다. 대표님 승인 전에는 만들지 않는 것을 권한다.
- **THEME**: 공시에는 "테마"가 없다. 레거시는 Naver 뉴스 제목 군집이었다(DAT-24 제외 원천, `plan/DAT.md:177`). 정직한 경로는 대표님이 선언한 테마 목록 → 공시의 제품·부문명·Wikidata P1056 에 대한 선언 매핑(검토 상태 PROPOSED/REVIEWED, `atlas_taxonomy` 와 같은 방식)이다. 모델 점수나 LLM 추론으로 테마를 붙이지 않는다.

## 5. PIT·정직성 규칙

간선 하나는 "어느 공시가 어느 기간에 이 쌍에 대해 무엇을 밝혔다"는 주장이다(`arrow_schema.rs:357-372`의 정의 그대로). 필수 칸:

- `source_id`(`sec_fsn`·`sec_10k_text`·`dart_annual_table`·`dart_annual_text`·`sampoq_sc`).
- 공시 id(SEC accession / DART rcpNo)와 서식(10-K·20-F·사업보고서), `period` = 회계기간 끝.
- `available_at`:
  - SEC = `acceptanceDateTime`(초 단위, EXACT).
  - DART = 접수일만 있으므로 `NEXT_SESSION`. 정규화기의 EXACT 고정을 풀어야 한다.
  - 제3자 데이터셋 = max(릴리스, 수신)(Sampoq 현행).
- 확신도(점수가 아닌 범주): `EXPLICIT_XBRL`(차원 사실, 결정적) · `EXPLICIT_TABLE`(공시 표의 매출처·매입처·발주처 칸, 결정적) · `TEXT_QUOTE`(산문에서 뽑은 것, 인용 범위 필수) · `THIRD_PARTY_MODEL`(Sampoq). 앞의 둘은 `HEALTHY`, 뒤의 둘은 `DEGRADED`.
- 근거 위치: `quote{text ≤ 300자, locator}`. locator 는 SEC = 문서 URL + 문자 오프셋, DART = rcpNo + dcmNo/eleId + 표 번호·행이다. 같은 공시를 다시 받아 같은 위치에서 같은 문장이 나오는지가 감사 기준이다.
- 비중이 공시에 있을 때만 `weight_raw/scale` 를 쓴다(만분율). 없으면 null 이다. 추정하지 않는다.
- 익명 거래상대("A사", `CustomerOneMember`)는 종목 간선을 만들지 않는다. 대신 회사 속성으로 "익명 고객 N, 상위 비중 x%"를 남긴다(집중도는 정보다).

**결정적 파서와 LLM 의 경계.** 결정적으로 처리하는 것:
- SEC FSN 차원 사실(부문 매출·고객 집중도·이름 있는 고객 멤버)
- DART 표 칸(머리가 매출처·매입처·구입처·발주처·주요 고객인 표)
- DART 제품 매출 비중 표

LLM 이 필요한 곳은 산문 두 군데다. 미장 10-K Item 1·Risk Factors 의 고객 문장(GIS Walmart 같은 재현율 누락 보완)과 국장 판매경로·산문의 고객(예스티 삼성전자, 파두 MS·Meta·Apple)이다. AGENTS.md §3 에 따라 LLM 은 승인된 공시 원문을 해석하는 역할만 맡는다. 출력은 원문 인용 범위가 붙은 후보 간선이고, 선정·진입·사이징에는 쓰지 않는다. 인용 문자열이 원문에 정확히 없으면 버린다(결정적 검증). 모델·프롬프트 판본을 행 속성에 남긴다. `filing_digests.v1` 이 이미 쓰는 모델·프롬프트 판본 식별 방식을 따른다(`analysis_schema.rs:520-527`). 지금은 개발 기간이라 로컬 LLM 이 꺼져 있어 이 단계는 LLM 재개 뒤 순서다.

## 6. 제안

### 6.1 생산자 구조

- **수집(Python provider, 기존 패턴)**:
  - `sec_fsds` 의 FSN 주소 수정 + 차원 사실 보존 모드. zip 을 그대로 읽어 흘리고 메모리에 통째로 올리지 않는다.
  - DART 사업보고서 `document.xml` 수집기. 키 경로는 기존 `dart_client` 를 쓰고 원문은 `filing_documents.v1` 에 넣는다(이미 있는 그릇).
  - 타법인 출자현황 API(STAKE).
  - 주석 일괄다운로드 [U 확인 후].
- **처리(Rust, `stock-analysis` 에 `relations` 모듈 또는 새 crate)**:
  - ① FSN `sub/num/dim` TSV 결합 → 부문 매출·고객 집중·이름 있는 고객 멤버.
  - ② DART `dart4.xsd` 원문 → 사업의 내용 2·3·4절 표 파서. 표 머리 사전으로 역할을 정하고 행 → (거래상대 이름, 금액, 비율).
  - ③ 거래상대 이름 → 종목 판정. 국장 = KIS·DART 회사명 + "㈜/(주)/주식회사" 정규화. 미장 = SEC `company_tickers` + 기존 Sampoq 판정 규칙. 판정하지 못한 이름은 `name:` 노드로 남긴다.
  - ④ `stock-lake` 커밋. 계산은 전부 일괄로 하고 회사별 JSON 은 만들지 않는다.
- **소비(Rust `stock-host` atlas)**: `atlas/lake.rs` 가 bars 를 보는 방식(파티션 `CURRENT` 세대 변화 때만 다시 읽기, `atlas/lake.rs:1-17`) 그대로 `canonical/relations` 를 읽어 `MarketGraph` 에 간선 색인을 둔다. `edge_kinds` 의 `no_producer`(`atlas.rs:1566-1582`)를 원천 상태로 바꾼다(KR 은 생산 전까지 `NO_PRODUCER` 유지, US 는 `OK` + "DEGRADED 원천" 사유).

### 6.2 저장

- 고객·공급: 기존 `relations.v1`(Parquet, `source=<id>/period=<YYYY>` 세대 커밋). 새 원천은 `source_id` 만 추가한다.
- 부문 매출 구성: **별도 데이터셋 `segments.v1` 을 권한다.** 칸: instrument_id · market · source_id · filing_id · form · fiscal_start · fiscal_end · axis · member(원문) · segment_name · revenue(정확한 십진수) · consolidated_revenue · share_bp · currency · available_at_ns · availability_policy · revision · supersedes · quality.
  - 이유 1: 부문 구성은 쌍의 관계가 아니라 회사 한 곳의 측정값이다.
  - 이유 2: 합계 = 연결 매출 같은 검증(위 GIS 사례)과 정정 revision 이 재무 데이터셋 규칙을 따라야 한다.
  - 이유 3: `relations.v1` 어휘는 닫혀 있다.
  - 대안: `relations.v1` 에 `OTHER` + `source_relation_kind=SEGMENT_REVENUE` + `dst=name:<부문>` + weight = 비중. 새 스키마가 필요 없는 대신 부문 합 검증·기간 키를 attrs 에 숨기게 된다. **리드 판단 요청**(열린 질문 1).

### 6.3 화면 계약(초안 — `plan/UI.md` §21 소유자 확정 필요)

- 간선(`ui.sector_graph.v1.edges` · `ui.relationship_graph.v1.links`)에 종류 `CUSTOMER` · `SUPPLY_CHAIN` 을 둔다. 방향 규칙은 a = 파는 쪽, b = 사는 쪽 하나다(relations `CUSTOMER` src→dst 그대로, `SUPPLIER` 는 dst→src 로 뒤집어 같은 방향으로 맞춘다). 그러면 `SUPPLY_CHAIN` 과 `CUSTOMER` 는 같은 선의 두 이름이 되므로, 화면 종류를 `SUPPLY`(공급 관계) 하나로 합치고 "누가 밝혔나"(`declared_by` = a|b)로 구분하는 안을 권한다. 열린 질문 2.
  - 칸: `{kind, a, b, declared_by, source_id, filing{market, id, form, period_end, url}, available_at, quality, basis(EXPLICIT_XBRL|EXPLICIT_TABLE|TEXT_QUOTE|THIRD_PARTY_MODEL), share_bp|null, quote{text, locator}|null}`.
  - 판정되지 않은 이름 상대는 종목 카드의 `counterparties_unlisted[{name, role, share_bp, source}]` 로만 보인다(선 없음).
- 부문: `ui.relationship_graph.v1.memberships[]` 에 `kind: SEGMENT` 를 더한다. 칸: `{name, member, share_bp, period_end, source_id, filing_id, available_at, quality}`. 흐름 지도 "여러 섹터에 걸친 종목"은 지금의 섹터 ETF `spans` 와 별도 근거 열로 둔다(같은 열에 섞지 않음).
- `edge_kinds` 상태: US CUSTOMER/SUPPLY = `OK`(사유 "Sampoq 제3자 추출 · 가중 0 · 2026-10-03부터 가용"). KR = 생산 전까지 `NO_PRODUCER`. THEME = `NO_PRODUCER` 유지.
- 러너·스캔 소비는 가중 0 관측부터 시작한다. 승격은 기존 게이트를 따른다. 백테스트 읽기는 `available_at ≤ 판단 시각` 만 허용한다. 따라서 Sampoq 는 과거 검증에 쓸 수 없다.

### 6.4 순서와 대략 노력 (설계·구현·테스트 포함, 측정 전 추정)

1. **지도에 기존 `relations.v1` 투영(US)**: 1~2일. atlas lake 리더 + 간선 색인 + `edge_kinds` 상태 + 골든 갱신.
2. **FSN 주소 수정 + FSN 한 달 측정**(2026_09, 56 MB): 반나절. 이름 있는 고객 멤버·부문 2개 이상 제출자 수를 유니버스 기준으로 센다. 표본 14/29를 전수로 확인한다.
3. **Rust FSN 차원 파서 → `segments.v1` + 고객 집중 속성 + 이름 있는 고객 간선**: 3~5일(스키마 등록·골든·stock-py 노출 포함).
4. **DART 사업보고서 원문 수집 → Rust 표 파서(2·3·4절) → `relations.v1`(`dart_annual_table`) + `segments.v1`(제품 비중 표)**: 5~8일. 수집은 유니버스 약 2,600사 × 목록 1 + 원문 1 이다. 일 한도 [U]에 맞춰 나누고, 원문은 사업보고서 1건이 수 MB 라 수 GB 단위가 된다. 이름 판정 사전 + `NEXT_SESSION` 정책 추가가 함께 들어간다.
5. **DART 주석 일괄다운로드 확인 → 영업부문 결정적 경로**: 확인 반나절, 채택 시 2~3일.
6. **산문 LLM 추출(인용 검증)**: LLM 재개 뒤 3~5일.
7. **THEME**: 대표님 테마 목록 선언이 먼저다. 매핑 파일·검토 상태는 1~2일.

1번만으로 미장 흐름 지도의 "공급/고객 = 계약 공백"이 실데이터 1,804선으로 바뀐다. 2~4번이 들어가야 PIT 이 정확한 원천(접수 시각 가용)이 생겨 스캔·예측 모델이 과거 시점에서 읽을 수 있다.

## 7. 열린 질문 (리드·대표님)

1. 부문 구성 저장: `segments.v1` 별도 데이터셋(권장)과 `relations.v1` OTHER 중 어느 쪽으로 할까.
2. 화면 선 종류: `SUPPLY_CHAIN`·`CUSTOMER` 두 이름을 유지할까, `SUPPLY` 하나 + `declared_by` 로 합칠까.
3. Sampoq(제3자 LLM 추출)를 화면에 실선으로 보여도 될까, 아니면 점선 "제3자 추출" 표기로 할까. AGENTS.md §3 의 LLM 역할 경계 안(승인 공시의 해석)으로 볼지는 리드 판단이 필요하다.
4. DART 운영 수집은 키 경로(`document.xml`)로 한다. 일 한도 확인과 수집 예약은 승인 사항이다(키 실행은 기존 1회성 예약 방식).
5. 웹 검색 "현재 관계" 층을 만들지 여부(권장: 만들지 않음).
6. HP TNIC(COMPETITOR 66.6만)는 gvkey 크로스워크가 없어 판정이 0이다. 이번 범위 밖이지만, 같은 투영 작업에서 COMPETITOR 선을 열려면 크로스워크 원천이 먼저 필요하다.

## 8. 확인 범위와 한계

- lake·캐시는 읽기 전용으로 열었다. 측정 스크립트·받은 문서 사본은 세션 임시 폴더(scratchpad)에 두었다. 정리할 때 맨 위 단계에서 확장자 글롭(`*.py *.txt *.html *.pdf`)으로 지웠는데, 그 폴더가 리드 세션과 공유돼 있어서 **다른 세션의 같은 확장자 파일까지 지워졌다**(하위 폴더는 손대지 않음). 경위는 리드 보고에 적었다. 저장소·`data/` 에는 영향이 없다.
- 그 밖의 lake 확인: `events/market=KR/source=dart_ds005` 파티션은 주요사항보고서(DS005) 사건이고 관계 자료가 아니다. FSN readme 는 "updated quarterly" 라고 쓰지만 목록 페이지는 월별 zip 을 내준다. 게시 주기는 [U].
- 공개 GET: SEC 약 95건(0.25초 간격, `SEC_USER_AGENT`), DART 뷰어 약 110건(1초 간격, 키 없음), OpenDART 안내 페이지 5건, Wikidata API 10건 + SPARQL 2건. 키가 필요한 호출은 하지 않았다.
- 표본은 각 30종목이다. 국장 표본은 분석 캐시가 있는 종목 쪽으로 치우쳤다. 미장 XBRL 분류(익명/이름)는 사람이 판정했다. 국장 고객·공급 판정도 사람이 판정했고, 산문 문맥의 역할 판정(예스티·한전기술)은 해석이 들어갔다.
- [U] 목록: FSN 전수 적중률 · DART 주석 일괄다운로드의 영업부문 포함 여부·로그인 필요 여부 · OpenDART 일 한도 · DART 뷰어 접속 한도 · OpenCorporates·GLEIF 현행 조건과 적중 · ON 고객 대조 · 자체 10-K 텍스트 추출 재현율.
