# plan/DAT — 데이터 (사다리 50 DATA PLANE · Capability readiness)

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 = `PLAN.md`. 설계 원문을 길이 때문에 요약하지 않는다.
> 판정 기준(IN-0013 §3): `[100·C]` = 공통 truth(봉·달력·신선도·PIT·기업행위) 또는 활성 패키지(S04·ACCUMULATE) required capability. `[R]` = 가설 검증 전 가중 0 인 연구축 — 활성 패키지가 required 로 선언하면 그 시점에 `[100]` 으로 승격.

## 3. DAT — 데이터 (가설이 있는 것만)

- [ ] DAT-14 `[100·C]` 완결성 리포트 결손 해소(`data_completeness.v1`, KR actionable 54/96·US 25/63): ① `MANAGE_DECISION` 에 `ManageContext` 22축 미각인 ② 시나리오 `target/rr` 90% null 사유 미각인 ③ `entry.rvol_band`·`spread_bps` 각인 부재 ④ `premarket_low` INTRADAY 40% 실채움 — S07 `absent` 재판정(STR-17) ⑤ US 후보 `scenario_*` 각인 없음.
  - 50 E: Decision Parquet(`decisions/`)에 `ManageContext` 전축·`target/rr`·`rvol_band`·`spread_bps` 컬럼을 계약으로(`arrow.decisions payload_json` → typed 컬럼 승격은 S8 E 에서 결정).
  - 판정: 결손 축이 활성 패키지 required 면 NOT_READY, optional 이면 `unknown_policy`.
- [ ] DAT-6 `[100·C]` KR 일봉 백필 잔여 34세션(381/415, KRX 서버측 장애 재시도).
- [ ] DAT-7 `[100·C]` SC-2 잔여: raw_factors momentum 3키 부활·스냅샷 retention 등록.
- [ ] DAT-9 `[100·C]` KIS 벌크 다중종목 시세 구분 검증.
- [ ] DAT-10 `[100·C]` 데이터 신선도 임계 실분포 보정·live 경로(stale 5/15/30분 = E2E 매트릭스 행).
- [ ] DAT-11 `[100·C]` 이벤트성 원천 `available_at` 계약(공시·뉴스·실적·매크로·8-K, 봉은 `pit_cutoff` 유지): DART 접수 시각 없는 당일 공시 00:00 stamp 룩어헤드 수리 → `available_at ≤ decision_at`, 시각 없으면 다음 세션부터(codex S0) · SEC `acceptance` = `available_at` · 재무(KIS·DART·SEC XBRL) = `fiscal_period`·`available_at`·restatement `revision`(`STRATEGY.md` §9).
  - 10 A(완료): `Pit4` 불변식(occurred ≤ available ≤ ingested ≤ decision) — 위반 = 오류.
  - 50 E: Python provider 가 raw → normalize → Arrow schema 까지만; `available_at` 결측 원천은 다음 세션 규칙을 정규화 단계에서 적용.
- [ ] DAT-12 `[100·C]` US 섀도우 진입 시점 spread·RVOL 입력 부재 → `RiskEngine` 전체 체인을 US 에 적용 못 함(S2-B 는 `portfolio_gates` 4판정식만). 생산자 후보 = Alpaca 스냅샷(호가 포함, 100종목 ≈1s) — 검증 시작 2026-09-19.
  - (IN-0056) 호가 계약: best bid/ask·size·level·venue·event/available/ingested 시각 typed schema, locked/crossed·zero size·stale 은 별도 quality state, spread 기준(mid/last) 고정·0 분모 금지 · 결정에 쓴 quote revision 을 Decision Memory 에 각인.
- [ ] DAT-13 `[100·C]` 배당락일 provider 부재(`holding_events.v1` 배당락 = ABSENT): KR = KRX 기준일·DART 배당결정 공시 파싱, US = Massive corporate actions(`lake/canonical/corporate_actions`, revision 보존).
  - (IN-0027) 기업행위 4객체 분리: raw event / adjustment factor / strategy-price policy / account mutation · effective time ≠ knowable time · delist exit valuation 정책 명시(생존편향 없는 replay).
- [ ] DAT-17 `[100·C]` 원천×온도×역할 배정 = `STRATEGY.md` §9 반영 완료(결정 a~f 2026-09-19); 잔여 = Form 4·FINRA 스캔 경로 승격 · 백업 키 5종 배선(`docs/research/2026-09-19-data-plane/providers-backup.md`) · Provider Registry(§9: canonical field 별 primary/fallback/UNSUPPORTED, 채택 전 조사 8항목) · Capability Registry(ARCH §5-9) 와 연결.
  - provider/data 연속성(IN-0018, 50 E): canonical field 마다 provider_id/version·entitlement/use scope·timestamp semantics·adjustment policy·currency/unit·revision policy 계약 · fallback 은 값이 있다고 primary 와 동등하지 않음 — adapter capability profile + semantic-equivalence 등급 · provider 전환 = source change event + 중요 field 는 overlap 비교 기간/허용 편차 통과 뒤 자동 승격 · raw payload 는 immutable generation, correction/backfill 은 새 revision · late arrival/backfill 이 과거 `decision_at` 판단을 못 바꾸게 replay mode 별 knowable-data 규칙 · symbol master/instrument_id 변경·상장·상폐·venue 이동 = revisioned event · 약관/entitlement 의 저장·재배포 제한을 capability 에 기록 · outage/fallback 원복에 hysteresis/cooldown(provider flapping 차단). 종결 = source 가 바뀌어도 provenance 에서 숨지 않고 replay↔live 차이 설명 가능.
  - (IN-0086) PIT 유니버스: membership 에 valid_from/to·listing status·venue·eligibility 사유 보존(상폐·합병·개명 종목도 과거 날짜 universe 에 잔존), eligibility 는 당시 knowable 데이터만 · universe snapshot id(또는 결정론 query hash)와 construction rule version 을 trial manifest·fingerprint 에.
  - (IN-0022) 피드 gap·재동기: source_seq 추적 = duplicate → idempotent drop / backward → CONFLICTED / 결손 → GAP_DETECTED · reconnect 는 delta 이어붙이기 금지, snapshot → delta 재동기 · seq 없는 provider 는 arrival id + checksum precision tier 로 선언.
  - (IN-0053) dedup key = source_id + source_event_id/revision + semantic kind(seq 없는 원천은 content fingerprint), live·replay 동일 규칙 · TTL 은 class 별이고 order/fill/corporate-action 은 ledger retention 과 동일 · late revision 은 duplicate 아님 · dedup store 손상 시 조용한 비우기 금지.
  - (IN-0031) 충돌 격리 3등급 = tolerance-equivalent / material / malformed · material = 자동 winner 금지, authority 별 정책(REQUIRED → ABSTAIN) · 충돌 해소 규칙도 versioned·replay 포함.
  - (IN-0046) provider 예산: registry 에 req/sec·concurrent·일/월 quota·월 비용 + budget priority(REQUIRED live truth > active enrichment > optional research) · retry 는 shared limiter 로 quota storm 차단 · 비용 초과 예상 시 optional 부터 degrade.
  - (IN-0091) provider 장애 drill: timeout·429·auth fail·malformed·stale cache·partial batch·fallback 충돌을 fault profile 로 정의하고 profile 마다 어느 capability 가 DEGRADED/STALE/NOT_READY 인지 기대표 고정 · 무관 capability 와 보유 포지션 보호는 계속 동작, 원복 hysteresis 검증 · drill 은 shadow/live-dry 에서 주기 실행.
- [ ] DAT-22 `[R]` 시장 맥락 feature 수집(KIS 시세·CNN) → lake `features` → 데스크 위젯·러너 관찰(대표님 2026-09-24 "kis api잘 뜯어서 필요한 데이터 가져와 … 매매에도 배선시키자 국장뿐 아니라 해외도 같이" · "그 데이터들 전부 자동매매 봇에 들어가야 해"). 판단 가중 0 — 러너는 선택 capability 로 읽고 결정 테이프에 각인만 하며, 가중은 L1 측정 뒤 별도 결정.
  - 저장(완료, d2): `lake/features/features/market=<KR|US>/scope=MARKET/period=<ts_ns 의 UTC 달>` · `instrument_id` = `MKT:KR`·`MKT:US`(닫힌 집합, 러너 합의 2026-09-24) · 키 = (instrument_id, ts_ns, feature_id, feature_version) · 행 규칙 = `stock_domain::feature_rows`(kind 별 값 열 · 쓰기 품질 HEALTHY/DEGRADED ↔ MISSING/UNSUPPORTED, STALE 은 읽는 쪽 판정 · 원천 충돌은 행을 쓰지 않고 job manifest `skipped` · 2000 ≤ ts ≤ available < 2100 · 한 커밋 한 키 한 값) · **추가만 허용**(커밋된 행을 빼거나 바꾸면 바인딩 거부, 같은 순간 정정은 표현 불가 — 첫 수신이 남음) · 바인딩 `stockcore.lake_commit_features`/`lake_read_features`/`market_features_partition`.
  - 명명 규칙: `<시장>_<계열>_<이름>` — 계열 = `mkt`(시장 수준 지수·게이지) · `breadth`(종목 수) · `preopen`(장전 예상) · `flow`(수급) · `rate`(금리). 러너 capability 이름은 이 id 에서 기계적으로 유도(runtime 소유).
  - 시각 의미: 장중 스냅샷 `ts_ns` = 응답 수신 시각(KIS 응답에 시각 필드 없음) · 일봉 `ts_ns` = 그 거래일 정규장 개장(봉 라벨 규칙), 값 = 그날 종가, **요청일보다 앞선 거래일만**(장중 당일 행은 확정 아님) · CNN `ts_ns` = CNN 이 밝힌 시각 · 모든 행 `available_at_ns` = 응답 수신 시각.
  - 거래일·세션 판정: intraday·preopen 묶음은 먼저 KIS 휴장일 조회 `CTCA0903R`(`opnd_yn`)를 부르고, 휴장일이거나 창 밖(장중 = `stockcore.kr_session_phase` continuous·closing 중 09:01~15:40, 장전 = 08:30~09:00)이면 시세 TR 을 부르지 않는다 — 휴장일 응답의 직전 값을 지금 관측으로 찍지 않기 위해서다(2026-09-24 추석 실측: 휴장일에도 폭·지수가 09-23 값 그대로 응답). 조회가 요청일을 답하지 못하면 모름 = job 종료코드 2(휴장으로 접지 않음). 판정은 `kr_mkt_open_day` 행으로도 남긴다 — 표면은 이것으로 장 마감·휴장 중 마지막 값을 "지연"이 아니라 "마감"으로 읽는다(`surface_http/market_context.rs`).
  - v1 feature(2026-09-24 KIS 실호출 확인분):

    | feature_id | kind(단위) | 원천 | 묶음·주기 | 낡음(읽는 쪽 제안) |
    |---|---|---|---|---|
    | `kr_breadth_{kospi,kosdaq}_{adv,dec,unch,limit_up,limit_down}` | QTY(종목 수) | KIS `FHPUP02100000` 0001·1001 | intraday · 장중 5분 | 15분 |
    | `kr_breadth_{kospi,kosdaq}_adv_ratio` | RATIO(0~1, 상승/(상승+하락)) | 같은 응답에서 산출 | intraday | 15분 |
    | `kr_mkt_{kospi,kosdaq,vkospi}_last` · `…_last_change_pct` | STAT(지수 수준) · RATIO(KIS 전일 대비율 %, 부호 포함) | KIS `FHPUP02100000` 0001·1001·0503 현재값 · `bstp_nmix_prdy_ctrt` | intraday · 장중 5분 | 장중 15분 · 장 밖은 마감값 |
    | `kr_mkt_ktb10y_etf_last` | PRICE(원) | KIS `FHKST01010100` 148070(KIWOOM 국고채10년) 현재가 | intraday | 장중 15분 · 장 밖은 마감값 |
    | `kr_mkt_open_day` | QTY(1 개장 · 0 휴장) | KIS `CTCA0903R` `opnd_yn`, `ts_ns` = 그 날짜 00:00 KST | intraday·preopen 실행마다(같은 값 재관측) | 표면이 오늘 날짜 행만 판정에 씀 |
    | `kr_mkt_vkospi` · `kr_mkt_kospi` · `kr_mkt_kosdaq` · `…_change_pct` | STAT(지수 종가) · RATIO(그날 KIS 전일 대비율 %) | KIS `FHPUP02120000` 0503·0001·1001 일별(한 번 100거래일, `--history-sessions` 만큼 거슬러) | daily · 매일 07:30 KST | 직전 거래일 종가까지 |
    | `kr_mkt_ktb10y_etf` | PRICE(원) | KIS `FHKST03010100` 148070 일별(수정주가) | daily | 직전 거래일 종가까지 |
    | `kr_mkt_fear_greed_kospi` + `_{momentum,strength,breadth,volatility,safe_haven}` | STAT(0 공포~100 탐욕) · 지수 `sample_n` = 산출 지표 수 | 산출 `stockbot_io.derive.kr_fear_greed`(`--derive kr_fear_greed`) — 이번 실행의 장중 현재값 + lake 일봉 이력 | intraday 실행마다 | 장중 15분 · 장 밖은 마감값 |
    | `kr_mkt_fear_greed_kospi_daily` + `_daily_<지표>` | STAT(0~100) | 같은 산출, 거래일 종가 기준(아직 없는 날만, 지표 행은 산출된 것만) | daily·intraday 실행마다 | 직전 거래일 종가까지 |
    | `kr_preopen_{kospi,kosdaq}_exp_change_pct` | RATIO(%) | KIS `FHKUP11750000` | preopen · 08:30~09:00 창 안에서만 | 창 끝까지 |
    | `kr_preopen_{kospi,kosdaq}_exp_{adv,unch,dec}` | QTY | 같은 응답 | preopen | 창 끝까지 |
    | `us_mkt_fear_greed_cnn` | STAT(0~100) | CNN graphdata(현재 + 1년 일별) | 매시 | 36시간 |
    | `us_mkt_fear_greed_cnn_{momentum,strength,breadth,put_call,volatility,junk_bond,safe_haven}` | STAT(0~100) | 같은 응답의 구성 7지표 현재 점수 | 매시 | 36시간 |

  - KOSPI 공포·탐욕(대표님 2026-09-24 "실시간 공탐지수로 해야지 … 낮동안의 실시간으로도 나오게"): kospi-fear-greed-index.co.kr 은 7지표 이름·20점 구간만 공개하고 지표별 원자료·점수화는 비공개(2026-09-24 확인) → 방법 정본 = `python/stockbot_io/derive/kr_fear_greed.py` 모듈 설명(모멘텀 = KOSPI÷125거래일 평균 · 변동성 = VKOSPI÷50거래일 평균(뒤집음) · 안전자산 = KOSPI−국고채10년 ETF 20거래일 수익률 차 → 250거래일 중간 순위 백분위(실시간 = 창 표본 120 이상, 일별 행 = 창 250 꽉 찬 때만) · 주가 강도 = 250거래일 종가 범위 안 위치 ×100 · 시장 폭 = (상승−하락)÷(상승+하락) → 50×(1+값) · 지수 = 산출 지표 평균, 3개 미만 MISSING · 입력은 lake 첫 수신 규칙). 첫 채움 = `--set daily --history-sessions 700 --derive kr_fear_greed` 1회(2026-09-24 실행 — 그때 규칙으로 쓴 2024-06-12~2025-04-15 일별 205행은 창 120~249 로 계산됐고 lake 는 추가만이라 남는다, 표면 1년 시계열(2025-04-16 이후 꽉 찬 창) 밖). 장중 첫 수신 = 09:01(09:00 정각 응답에 전 거래일 값이 남는지는 가설).
  - 실측으로 보류(조회 조건 확인 전 수집 안 함): 채권금리 `FHPST07020000`(output2 앞 11행 필드 밀림, 국고 3/10년·회사채 포함 — 정상 행만 가능) · 풋/콜 `FHPIF05030100`(행사가 100개만, ATM 구간 누락) · 시장별 투자자 `FHPTJ04030000`(문서 예시 999/S001 만 값, 코드 뜻 미확인) · 신고가·신저가(`FHPST01870000` 은 순위 30행 — 개수 아님). 가설(2026-09-24 측정이 추석 휴장일이라 판정 무효 — 2026-09-28 장중 재측정): VKOSPI 현재값의 장중 갱신 여부(지금은 받은 값 그대로 `kr_mkt_vkospi_last`) · 프로그램매매 `FHPPG04600101` 의 당일 행.
  - 잔여: ① KOSPI 공포·탐욕 v1 의 빈 칸 — 풋/콜(KOSPI200 옵션 거래량 원천) · 정크본드(회사채·국고채 금리차 원천, 위 `FHPST07020000` 보류 해소 뒤) · 주가 강도·시장 폭의 본뜻(52주 신고가·신저가 종목 수 · 상승·하락 거래량)은 종목 일봉이 lake 에 들어온 뒤(bars.v2 일봉 ingest) ② 스케줄 등록(Windows 작업 스케줄러 = 대표님 승인 대상 — intraday·preopen `--derive` 5분, daily 07:30, CNN 매시) ③ 러너 배선(runtime 소유, S-8 뒤: 외부 feature 레지스트리 → lake 읽기 PIT → 선택 capability read set → 결정 테이프 → L1) ④ 5분 주기 계보(`source_revisions`) 누적 크기 실측 뒤 압축 여부 ⑤ 특수 개장일(수능일 10:00~16:30 · 연초 첫 거래일 10:00 개장) 미반영 — 수집 창(09:01~15:40)·표면 세션·일별 폭(15:30)이 그날 틀리므로 달력 원천(`plan/LIVE.md` LIVE-12)에서 한 번에, 그 전까지 그날은 스케줄에서 빼는 것이 안전 ⑥ `--derive` 이력 읽기 비용 — 매 실행 36개월 전 행을 파이썬 dict 로 읽는다(장중 행이 쌓이면 달마다 ~3.8만 행): `lake_read_features` 에 feature 필터(Rust 쪽)를 넣고 스케줄 등록 전 실측 ⑦ 첫 장(2026-09-28) 실측 — 09:00 정각 응답 · VKOSPI 장중 갱신 · 풋/콜 전광판 연속조회.
- [ ] DAT-1 `[R]` 외국인·기관 순매수의 **종목 단면** 예측력 자체 검증(외부 문헌 부재). 통과 전 가중 0(구 AB-0002·S12-c).
- [ ] DAT-2 `[R]` 섹터 RS 수치축(대표님 2026-09-15): 종목→섹터 매칭 후 섹터별 구성종목 수익률 평균(KRX 지수 불요, 일변화율). 대조 소스 = 아카이브 index_bars·KIS `FHPUP02140000`. 활성 패키지가 등급 4축 required 로 선언하면 `[100]`.
- [ ] DAT-3 `[R]` KIS 신용잔고 일별추이 provider(구 RD-8.11①). 반대매매 압력 가설. 나머지 4종(ETF NAV·배당일정·체결강도·우선주 괴리)은 STR-9 배당일정만 취함.
- [ ] DAT-4 `[R]` MOTIE/관세청 수출 → 섹터 지수 선행 상관 백테스트(release-date PIT). 통과 전 보조 배점만(구 SH-9.3).
- [ ] DAT-5 `[R]` 공매도 금지 4구간(`STRATEGY.md` §2) 레짐 단절 표기를 측정 산출물에 명시(구 SH-5.6).
- [ ] DAT-8 `[R]` US 실적·추정·애널리스트·감성 축(Bigdata·Alpaca 실측 = `STRATEGY.md` §9): CONTEXT_ONLY, UNKNOWN≠0, `BIGDATA_API_KEY` 필요. 승인 2026-09-14.
- [ ] DAT-15 `[R]` 섹터→종목 전파 맵(§9, BP-10): 일봉 원장으로 `empirical_transmission` 산출, `business_relationship` 과 분리, KR↔US 방향 edge. U14 전 가중 0. 데스크 v2 상관 간선 v0 의 데이터 원천.
- [ ] DAT-16 `[R]` US 옵션·short flow 역할 검증(U13 가설 목록 = Options Intelligence v1, `STRATEGY.md` §15) — 가설 있는 feature 만.
- [ ] DAT-18 `[R]` 테마·관계 taxonomy v1(`STRATEGY.md` §3-6, `data/knowledge/theme_taxonomy.v1`): T2 섹터(자동) → T1 테마 seed ≈30(lock 아님, `theme_id` 안정·registry ≠ ABI; 초안 대표님 검토 → 조사원+LLM 추출) → T0 간선. `valid_from` PIT · 월 1회+공시 트리거 재분류 큐 · `THEME_SCREEN` 태그 · U15.
- [ ] DAT-19~21 `[R]` `instrument_profile.v1`(`ARCHITECTURE.md` §2-c 표)의 빈 원천: **19** 종목→테마 가중 간선 3축(사업·테마·모멘텀 + 출처·PIT) · **20** 기업 관계 그래프(관계 유형 6 + 페어 상관) · **21** 이벤트 taxonomy 태깅. 배선 S6 ②~③(대시보드 작업 시).
