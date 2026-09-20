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
