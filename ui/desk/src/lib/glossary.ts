/**
 * 생산자 코드 → 화면 말(표현 전용 사전) — plan/UI.md §15 화면 규칙 "코드는 자연어로"(2026-09-24 대표님 "코드 언어를 그대로
 * 내뱉는데 … 자연어 매칭을 시켜서 보여줘야지").
 *
 * 값·판정을 새로 만들지 않는다: 생산자가 정한 코드를 한국어 이름으로 옮길 뿐이다. 어휘는 실데이터 응답(§15 조회 모델 전부)에서
 * 실제로 나온 코드만 담았다. 사전에 없는 코드는 원문 그대로(`known: false`) — 화면은 원 코드를 흐린 고정폭으로 보이고
 * "번역 없음" 툴팁을 단다(숨기지 않는다). 세션 이름은 format.ts `sessionLabel`, 사건 유형은 EventLine `EVENT_TYPE_LABEL` 이 정본이다.
 */

import { reasonByCode, reasonTerm } from './reasons.svelte';

export type Domain =
  | 'status'
  | 'deskPatternCause'
  | 'setupAbsentCause'
  | 'lastPriceBasis'
  | 'basis'
  | 'authority'
  | 'lane'
  | 'strategy'
  | 'style'
  | 'sectorFlag'
  | 'scanMode'
  | 'importance'
  | 'risk'
  | 'calendarKind'
  | 'confirmation'
  | 'reaction'
  | 'document'
  | 'whatChanged'
  | 'eps'
  | 'epsReason'
  | 'category'
  | 'flowState'
  | 'freshness'
  | 'mode'
  | 'capability'
  | 'alert'
  | 'quality'
  | 'source'
  | 'judgment'
  | 'axis'
  | 'severity'
  | 'value'
  | 'reportKey'
  | 'candidateState'
  | 'entryState'
  | 'terminal'
  | 'noTrade'
  | 'counterfactual'
  | 'dataQuality'
  | 'lifecycle'
  | 'supervisorPhase'
  | 'positionPhase'
  | 'sleeve'
  | 'measureBand'
  | 'measureCause'
  | 'measureConfidence'
  | 'captureStage'
  | 'captureSource'
  | 'measureBucket'
  | 'rebaseStatus'
  | 'runnerObs'
  | 'setup'
  | 'setupTiming'
  | 'setupArchetype'
  | 'setupPlaybook'
  | 'setupState'
  | 'setupRole'
  | 'setupBucket'
  | 'setupRunner'
  | 'setupPivot'
  | 'capitalSchema'
  | 'setupEligibility'
  | 'setupEligibilityShort'
  | 'runnerGateStatus'
  | 'runnerGateNotJudged'
  | 'runnerLevelsBlank'
  | 'playbook'
  | 'capitalRecorded'
  | 'lakeListing'
  | 'lakeListingDetail'
  | 'runnerObsCode'
  | 'gateVerdict'
  | 'gateNumber'
  | 'gateNotPreviewed'
  | 'gateCondition'
  | 'killState'
  | 'family'
  | 'horizon'
  | 'discoveryAxis'
  | 'side'
  | 'orderState'
  | 'reservation'
  | 'runtimeSource'
  | 'alertSeverity'
  | 'alertState'
  | 'deploymentState'
  | 'service'
  | 'clock'
  | 'readiness'
  | 'tapeKind'
  | 'tapeNumber'
  | 'tapeState'
  | 'tapeReason'
  | 'tapeCategory'
  | 'zoneAdd'
  | 'zoneNoted'
  | 'replayMode'
  | 'invalidation'
  | 'attribution'
  | 'execMode'
  // §17 시장 후보(단계 4) — 실데이터 export(2026-09-26)·미장 후보·core 스크린·검색식 영수증에 나온 코드.
  | 'origin'
  | 'matchStatus'
  | 'rejection'
  | 'gate'
  | 'funnelStage'
  | 'runnerFunnel'
  | 'thesisState'
  | 'invalidationCode'
  | 'watchAction'
  | 'registration'
  | 'classification'
  | 'factorFamily'
  | 'coreFlag'
  | 'coreBlank'
  // 지분 공시 사실 키(rust legacy_import/ownership.rs facts) · SEC Form 4 거래 코드
  | 'ownershipFact'
  | 'secTxCode'
  | 'exclusion'
  | 'capabilityCode'
  | 'tag'
  // §18 포트폴리오·복기(단계 5)
  | 'arm'
  // §18 entry_arms(U5 진입 반사실 갈래)
  | 'entryArmReason'
  | 'entryBasis'
  | 'precisionTier'
  | 'economicBook'
  | 'intervention'
  | 'bookComponent'
  | 'inputSnapshot'
  | 'exchange'
  | 'chartPattern'
  | 'priceSession'
  // §20 계좌 · 시스템(단계 6)
  | 'realized'
  | 'tossOrder'
  | 'capital'
  | 'flowKind'
  | 'collector'
  | 'fence'
  | 'completeness'
  | 'pipelineStage'
  // §21 지도·자료실(단계 7)
  | 'linkKind'
  | 'nameStatus'
  | 'docKind'
  | 'knowledgeKind'
  | 'symbolConfidence'
  | 'lakeCoverage'
  | 'relationType'
  // §21.1 관계망 v2
  | 'edgeKind'
  | 'edgeStatus'
  | 'reviewState'
  | 'membership'
  // §22 운영 명령(단계 8)
  | 'humanCommand'
  | 'commandPhase'
  | 'commandBlock'
  | 'commandIntake'
  | 'rejectReason'
  // §15 세션 브리핑(시장 탭 × 단계, 계약 메모 2026-09-27)
  | 'briefPhase'
  | 'factBasis'
  | 'inputRole'
  // §23 참조 데이터 생산자(지평 점수 · 슬리브 신호)
  | 'scoreHorizon'
  | 'horizonStatus'
  | 'researchSleeve'
  | 'sleeveStatus'
  | 'researchCode'
  // 2026-09-27 대표님 "P-06 매크로 팝업에 원 코드·JSON 없이" — 캘린더 행(ui.calendar.v1)에 실제로 나온 코드
  | 'policyVersion'
  | 'earningsKey'
  | 'earningsBasis'
  | 'earningsHour'
  | 'reactionAxis'
  // 러너 표시 평가(세대 10 — §16·§18·§19)
  | 'markSource'
  | 'cohort'
  | 'evidenceLabel'
  // 꿀종목(HIDDEN_GEM) 입력 — ui.screener.v1 hidden_gem(커널 판정 코드)
  | 'gemVerdict'
  // 계좌 성장곡선 점의 출처(ui.account.v1 curve basis)
  | 'curveBasis'
  // 세션 리포트 시장 맥락의 국면 라벨(stockbot/market_data/market_regime.py · market_context_builder.py 어휘)
  | 'regime'
  // 세션 리포트 관심종목·시나리오 변동 사유(생산자 코드)
  | 'changeReason'
  // 스캔 엔진 신호(engine_votes)
  | 'engineVote'
  // 시스템 · 데이터(ui.data_health.v1) — 수집 원천 id · 표면 export 구획 이름
  | 'dataSource'
  | 'exportSection'
  // 종목분석 요약(2026-09-27) — 생산자 metric_evaluations.v1 · 피오트로스키 구성 · 컨센서스 추천 분포
  | 'metric'
  | 'metricPosition'
  | 'metricVerdict'
  | 'piotroskiItem'
  | 'recommendation'
  | 'researchHealth'
  // §17.1 시장 후보 정보 카드(ui.candidate_detail.v1 · ui.scenario_request.v1, 2026-09-27) — 실파일·실응답에 나온 코드
  | 'scoreAxis'
  | 'scoreState'
  | 'scoreMeaning'
  | 'gradeAxisRule'
  | 'signal'
  | 'usEngine'
  | 'engineFamily'
  // 자동매매 · 모의투자(DESK2, ui.runtime_paper.v1 · ui.runtime_venue_compare.v1) — 실행 장소 · execd 모의 venue 상태 · 대회 조건
  | 'venue'
  | 'venueState'
  | 'paperReason'
  | 'venueReport'
  | 'fileFreshness'
  | 'unknownSource'
  | 'reconcileState'
  | 'conditionStatus'
  | 'presence'
  // 러너 모의 계좌(ui.runtime_paper_accounts.v1) — 러너 상태 파일 `paper_account_status.v1` 코드 · 선언 상태
  | 'runnerPaperState'
  | 'runnerPaperReason'
  | 'runnerReport'
  | 'paperDeclaration'
  | 'thesisType'
  | 'expectedPath'
  | 'predicate'
  | 'matchBasis'
  | 'floorSource'
  | 'scenarioVerdict'
  | 'scenarioState'
  | 'detector'
  | 'detectorReason'
  | 'rectState'
  | 'levelSource'
  | 'keyLevel'
  | 'guardExpr'
  | 'invalidationKind'
  | 'approachRoute'
  | 'scenarioGate'
  // §18.1 복기 귀인(ui.runtime_review_attribution.v1, 2026-09-28) — 서버 코드만
  | 'exitClass'
  // 회고의 대안 청산 규칙(review_alternative_exits.v1, 2026-10-06) — 서버 코드만
  | 'altExitRule'
  | 'exitFamily'
  | 'verdict'
  | 'verdictStatus'
  | 'reviewStage'
  | 'funnelDrop'
  | 'pathKind'
  | 'pathBasis'
  | 'pathStatus'
  | 'reviewPeriod'
  | 'reviewScope'
  // P-06 경제지표 팝업(2026-09-28) — ui.calendar.v1 행의 `market`(발표 국가·통화권)과 `code`(지표) — 실응답에 나온 코드
  | 'calendarRegion'
  | 'macroIndicator'
  // P-08 지수 팝오버(2026-09-28) — ui.index_strip.v1 항목 `kind` · `session` — 실응답에 나온 코드
  | 'indexKind'
  | 'indexSession'
  // §19.2 종목 종합 전망(ui.instrument_outlook.v1, 2026-09-28) — 서버 규칙표 결과 코드·사실 출처만
  | 'outlookStatus'
  | 'outlookPattern'
  | 'outlookGem'
  | 'outlookAcc'
  | 'outlookVerdict'
  | 'outlookGate'
  | 'outlookTrend'
  | 'outlookSummary'
  | 'outlookTopic'
  | 'outlookSource'
  | 'outlookBasis'
  // 지금 계획(ui.symbol_plan.v1, 2026-10-03 STR-24) — 서버 계획 상태·좌표 출처·사다리 칸·조건·반대 근거 코드
  | 'planStatus'
  | 'planCoordinates'
  | 'planLeg'
  | 'planLegSource'
  | 'planCondition'
  | 'planAgainst'
  | 'planStarter'
  // 지금 계획 §4-1 무효화 모델(2026-10-04 STR-27) — 서버 계획 모델·X/H 규칙·청산 갈래·약화 기록 코드
  | 'planModel'
  | 'planInvalidation'
  | 'selectMissing'
  | 'selectIneligible'
  | 'selectScope'
  // 보유 일정 배당락(DAT-13, 2026-10-07) — 서버 `ex_dividend.rows[]` 의 근거·원천 일치·충돌 칸·원천 코드
  | 'exDividendBasis'
  | 'exDividendAgreement'
  | 'exDividendField'
  | 'dividendSource';

const DICT: Record<Domain, Readonly<Record<string, string>>> = {
  status: {
    LIVE: '실시간',
    LIVE_OK: '정상 수신',
    OK: '정상',
    VALID: '정상',
    PARTIAL: '일부만',
    PENDING: '대기 중',
    EMPTY: '비어 있음',
    UNSUPPORTED: '미지원',
    STALE: '지연',
    BROKEN: '손상',
    // 생산자가 퇴역한 동결 구획(구 Python 스캔·러너, 2026-10-03 동결본) — 현재 관측이 아님.
    RETIRED_PRODUCER: '생산자 퇴역',
    // 보유 일정 축(ui.runtime_holding_events.v1): 생산자 미결합 · 절반 이상 미판독.
    ABSENT: '원천 없음',
    DEGRADED: '저하',
    SECTION_PARTIAL_ERROR: '구획 일부 오류',
    MISSING: '없음',
    CLOSE: '마감값',
    PRODUCED: '생성됨',
    NOT_PRODUCED: '생성 안 됨',
    OBSERVED: '관측됨',
    NOT_READY: '준비 안 됨',
    SUPPORTED: '지원',
    PRESENT: '있음',
    REJECTED: '거부됨',
    NOT_APPLICABLE: '해당 없음',
    WRITTEN: '기록됨',
    UNREADABLE: '읽을 수 없음',
    UNAVAILABLE: '산출 불가',
    UNAVAILABLE_NO_APPROVED_MODEL: '검증된 모델 없음',
    UNAVAILABLE_INSUFFICIENT_INPUTS: '입력 부족',
    INSUFFICIENT_SAMPLE: '표본 부족',
    INSUFFICIENT_COVERAGE: '커버리지 부족',
    SOURCE_DATE_MISMATCH: '원천 날짜 불일치',
    SECTION_UNSUPPORTED: '미지원 구획',
    SECTION_SOURCE_DATE_MISMATCH: '원천 날짜 불일치',
    NOT_WIRED: '아직 발행 안 됨',
    LLM_UNAVAILABLE: 'AI 해설 없음',
    NO_FACTS: '쓸 사실 없음',
    // §24 해석 생산자의 AI 요약 상태.
    NOT_ATTEMPTED: '시도 안 함',
    STALE_IDENTITY: '원문 갱신 — 재생산 대기',
    DOC_REJECTED: '원문 수집 불가',
  },
  basis: {
    LATEST_COMPLETED_KR_SESSION: '직전에 끝난 국장 세션',
    SECTION: '구획 시각',
    EXPORT_CUTOFF: 'export 시각 기준',
    FILE_MTIME: '파일 수정 시각',
    DOCUMENT: '문서 원문',
    BODY: '본문',
    TITLE_ONLY: '제목만',
    UNMEASURED_PRIOR: '측정 전 기본값',
    NEXT_OPEN_TO_CLOSE: '다음 날 시가→종가',
    PRODUCER: '생산자 기록',
    FIRST_SEEN: '처음 본 시각',
    LAKE_AVAILABLE_AT: '수집 수신 시각',
  },
  authority: {
    SHADOW_DECISION: '섀도 판단(실주문 없음)',
    // 아래 판단 권한 0 코드는 '관측'으로 부른다 — '관찰'은 러너 레인 상태(WATCHING)라 섞지 않는다(widgets/state/observe.ts).
    OBSERVE_ONLY: '관측 전용',
    CONTEXT_ONLY: '참고 전용',
    EXPLANATION_ONLY: '설명 전용',
    DISPLAY_ONLY: '표시 전용',
    RESEARCH_ONLY_NOT_EXECUTION: '연구 전용 — 주문 입력 아님',
    RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION: '연구용 사전 점수 — 주문 입력 아님',
    WATCH_ONLY: '관측 전용',
    OBSERVATION_WEIGHT_0: '관측 태그 — 가중 0',
    OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY: '관측 전용 — 선정·진입에 쓰지 않음',
    NO_CROSS_HORIZON_OVERALL_SCORE: '지평끼리 합산하지 않음',
  },
  lane: {
    REQUESTED: '요청',
    WATCHING: '관찰',
    WATCH: '관찰',
    READY: '진입 준비',
    ENTERED: '진입',
    EXPIRED: '만료',
    INVALIDATED: '무효',
    REJECTED: '거부',
  },
  strategy: {
    BREAKOUT_WAIT: '돌파 대기',
    SWING_BREAKOUT: '스윙 돌파',
    SWING_PULLBACK: '스윙 눌림',
    PULLBACK_TREND: '추세 눌림',
    SCREENER_THEME_LEADER: '테마 주도주',
    SCREENER_SEPA_STAGE2: 'SEPA 2단계',
    SCREENER_SECTOR_ROTATION_LEADER: '섹터 순환 주도주',
    SCREENER_EARNINGS_SURPRISE_DRIFT: '실적 서프라이즈 추세',
    SWING_PULLBACK_BUY: '스윙 눌림 매수',
    EVENT_CONTINUATION: '이벤트 지속',
    SUPPORT_WAIT: '지지 대기',
    REVERSAL_CONFIRM_WAIT: '반전 확인 대기',
    SWING_TREND: '스윙 추세',
    SWING_TREND_FOLLOW: '스윙 추세 추종',
    WYCKOFF_SPRING: '와이코프 스프링',
    GAP_FOLLOW: '갭 추종',
    EVENT_DRIVEN: '이벤트 주도',
    SCREENER_SWING_QUALITY: '스윙 품질',
    SCREENER_MEGA_MULTIDAY: '대형 다일 돌파',
    SCREENER_MEGA_MULTIDAY_NEAR: '대형 다일 돌파 근접',
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR: '대형 다일 추세 템플릿 근접',
    SCREENER_PULLBACK_MOMENTUM_LEADER: '눌림 모멘텀 주도주',
    SCREENER_SUPPLY_LEADER: '수급 주도주',
    SCREENER_SHORT_SQUEEZE_SETUP: '숏 스퀴즈 셋업',
    SCREENER_52W_HIGH_LEADER: '52주 신고가 주도주',
    SCREENER_LIMIT_UP_IMMINENT: '상한가 임박',
    RETEST_WAIT: '돌파 뒤 리테스트 대기',
    VWAP_RECLAIM_WAIT: 'VWAP 회복 대기',
    TRENDLINE_WAIT: '추세선 터치 대기',
    IMMEDIATE: '즉시 진입',
    EVENT_GAP_FILL: '이벤트 갭 메우기',
    VALUE_PULLBACK_BUY: '가치 눌림 매수',
    S04_SWING_BREAKOUT: 'S04 스윙 돌파',
    S04_swing_breakout: 'S04 스윙 돌파',
    S03s_pullback_swing: 'S03s 스윙 눌림',
    ACC_HIDDEN_GEM: 'ACC 꿀종목 적립',
  },
  style: {
    SWING: '스윙',
  },
  sectorFlag: {
    LEADING: '선도',
    LAGGING: '부진',
  },
  scanMode: {
    INTRADAY: '장중 스캔',
    CLOSE: '마감 스캔',
    PREMARKET: '장전 스캔',
  },
  importance: {
    CRITICAL: '매우 중요',
    HIGH: '중요',
    MEDIUM: '보통',
    INFO: '참고',
  },
  risk: {
    RISK: '위험',
    CAUTION: '주의',
    INFO: '정보',
  },
  calendarKind: {
    MACRO: '경제지표',
    EARNINGS: '실적',
  },
  confirmation: {
    RISK_CONFIRMED: '위험 신호 확인',
    CONFIRMED_RISK_ON: '위험선호 확인',
    CONFIRMED_RISK_OFF: '위험회피 확인',
    POSITIVE_CONFIRMED: '긍정 반응 확인',
    MIXED_REACTION: '엇갈린 반응',
    PARTIAL_REACTION: '일부 반응만 확인',
    REACTION_UNVERIFIED: '반응 측정 근거 미확인',
    FLAT_REACTION: '관측된 가격 변화 없음',
    UNOBSERVED: '반응 관측 안 됨',
  },
  reaction: {
    T30M_OBSERVED: '발표 뒤 30분 관측',
    T30M_MEASUREMENT_INVALID: '발표 뒤 30분 측정값 유효성 미충족',
    PARTIAL: '일부 반응 관측',
    UNVERIFIED: '측정 근거 미확인',
    UNOBSERVED: '관측 안 됨',
  },
  document: {
    PARSED: '본문 읽음',
    METADATA: '목록 정보만',
    NOT_REQUESTED: '본문 요청 안 함',
    PENDING: '본문 대기',
    FETCH_FAILED: '본문 받기 실패',
    // §24 해석 생산자의 원문 수집 상태.
    FETCHED: '원문 받음',
    CACHED: '원문 보관본',
    COLLECTED: '기사 본문 받음',
    NO_CREDENTIAL: '자격 없음 — 원문 미수집',
    REFUSED: '수집 정책상 제외',
    TOO_SHORT: '본문 너무 짧음',
    NOT_ATTEMPTED: '이번 실행 미수집',
    EMPTY: '원문 비어 있음',
  },
  whatChanged: {
    ABOVE_CONSENSUS: '예상 상회',
    MATCHED_CONSENSUS: '예상 부합',
    ACTUAL_WITHOUT_CONSENSUS: '예상치 없이 발표',
    ACTUAL_UNAVAILABLE: '발표값 없음',
  },
  eps: {
    PROFIT_GROWTH: '이익 증가',
    PROFIT_DECLINE: '이익 감소',
    LOSS_WIDENING: '적자 확대',
    TURN_TO_LOSS: '적자 전환',
    LOSS_NARROWING: '적자 축소',
    UNAVAILABLE: '산출 불가',
  },
  epsReason: {
    EPS_ESTIMATE_MISSING: 'EPS 예상치 없음',
    DISPLAY_ENRICHMENT_LIMIT: '표시 보강 한도',
    PRIOR_YEAR_ACTUAL_NOT_RETURNED: '전년 실적 미수신',
  },
  category: {
    MARKET: '시장',
    MONETARY_POLICY: '통화정책',
    OFFICIAL_FED_UPDATE: '연준 공식 발표',
    TRADE: '무역',
    SEMICONDUCTOR: '반도체',
    RATES: '금리',
  },
  flowState: {
    FOREIGN_BUY: '외국인 매수 우위',
    MIXED: '혼조',
    neutral: '중립',
  },
  freshness: {
    fresh: '최신',
    recent: '최근',
    stale: '지연',
  },
  mode: {
    shadow: '섀도 운용',
    paper: '모의투자',
    live: '실거래',
    // 러너 heartbeat 의 실행 모드(ExecutionMode — 세대 10부터 모드 배지의 원천).
    REPLAY: '재현',
    SHADOW: '섀도 운용',
    LIVE_DRY_RUN: '실전 모의',
    LIMITED_LIVE: '제한 실거래',
    PRODUCTION_LIVE: '실거래',
  },
  capability: {
    DISABLED: '주문 불가',
    SHADOW_READ_ONLY: '섀도 — 읽기 전용',
  },
  alert: {
    KILL_SWITCH_ON: 'KILL 작동',
    ENTRY_PAUSED: '신규 진입 정지',
    DATA_STALE: '데이터 지연',
    SECTION_BROKEN: '구획 손상',
    FALLBACK_IN_USE: '대체 원천 사용 중',
  },
  quality: {
    OFFICIAL_SCHEDULE: '공식 일정',
    OFFICIAL_CURRENT_SERIES: '공식 최신 시계열',
    SUPPLEMENTAL_ONLY: '보조 원천만',
    FAIRECONOMY_WEEKLY_EXPORT: 'FairEconomy 주간 일정',
    CLEVELAND_FED_NOWCAST: '클리블랜드 연은 나우캐스트',
    INSUFFICIENT_COVERAGE: '원천 적용 범위 부족',
  },
  source: {
    kis: 'KIS(한국투자증권)',
    yahoo: 'Yahoo Finance',
    'yahoo v8 chart (caret index symbols)': 'Yahoo Finance',
    BYBIT_XSTOCK_SPOT: '바이비트 xStock 현물',
    BYBIT_TRADFI_PERP: '바이비트 전통자산 무기한',
    EQUITY_PERPETUAL_PROXY: '주식 무기한 대리',
    EQUITY_PERPETUAL: '주식 무기한',
    BACKED_EQUITY_TOKEN_SPOT: '주식 담보 토큰 현물',
    DEPOSITARY_RECEIPT: '예탁증서',
    HL_HIP3_PERP: '하이퍼리퀴드 무기한',
  },
  judgment: {
    JUDGED: '판정됨',
    PENDING: '판정 대기',
  },
  severity: {
    critical: '위험',
    warning: '경고',
    info: '알림',
    ACTION: '조치 필요',
  },
  /** 리포트·원천 값에 나오는 그 밖의 코드(실데이터 리포트 본문에서 나온 것만). */
  value: {
    AUTO_SCAN: '자동 스캔',
    REGISTERED: '등록',
    REMOVED: '제외',
    ACTIVE: '활성',
    INACTIVE: '비활성',
    LOCAL_CACHE: '로컬 캐시',
    DAY: '일',
  },
  /** 세션 리포트 본문의 생산자 키 → 이름표(실데이터 리포트 키만 — 없는 키는 원문 그대로). */
  reportKey: {
    breadth: '시장 폭',
    sectors: '섹터',
    flows: '수급',
    candidate_changes: '후보 변화',
    scenario_changes: '시나리오 변화',
    watchlist_changes: '관심종목 변화',
    market_context: '시장 맥락',
    live_indices: '실시간 지수',
    sector_rs: '섹터 RS',
    market_flows: '시장 수급',
    scenario_transition_events: '시나리오 전이 기록',
    watchlist_transition_events: '관심종목 변동 기록',
    symbol: '종목',
    name: '이름',
    code: '코드',
    sector: '섹터',
    board: '보드',
    market: '시장',
    rank: '순위',
    at: '시각',
    session: '세션',
    state: '상태',
    source: '출처',
    kind: '종류',
    basis: '기준',
    metric: '지표',
    reason: '사유',
    blank_reason: '공백 사유',
    blank_reasons: '공백 사유들',
    candidate_id: '후보 ID',
    request_id: '요청 ID',
    scenario_id: '시나리오 ID',
    scan_run_id: '스캔 실행 ID',
    event_id: '사건 ID',
    event_type: '사건 종류',
    from_state: '이전 상태',
    to_state: '바뀐 상태',
    effective_date: '적용일',
    evidence_revision: '근거 개정',
    scenario_revision: '시나리오 개정',
    bar_revision: '봉 개정',
    feature_revision: '특징 개정',
    registration_provenance: '등록 출처',
    registration_source: '등록 원천',
    source_context: '출처 맥락',
    scan_strategy: '스캔 전략',
    member_count: '구성 종목 수',
    cap_weighted_return_pct: '시총가중 수익률(%)',
    market_return_pct: '시장 수익률(%)',
    rs_pct: 'RS(%)',
    is_leading: '선도',
    is_lagging: '부진',
    foreign_cum5_krw: '외국인 누적 5일',
    foreign_cum20_krw: '외국인 누적 20일',
    foreign_net_z20: '외국인 순매수 강도(20일 z)',
    inst_net_z20: '기관 순매수 강도(20일 z)',
    flow_asof_session: '수급 기준 세션',
    asof_session: '기준 세션',
    computed_at_utc: '계산 시각(UTC)',
    fetched_at_utc: '수신 시각(UTC)',
    breadth_internals: '시장 폭 세부',
    boards: '보드별',
    advances: '상승 종목',
    declines: '하락 종목',
    unchanged: '보합 종목',
    advance_decline_ratio: '상승/하락 비',
    net_advance_pct: '순상승 비율(%)',
    net_advance_pct_ma: '순상승 비율 이동평균',
    above_ma20_pct: '20일선 위 비율(%)',
    above_ma50_pct: '50일선 위 비율(%)',
    above_ma200_pct: '200일선 위 비율(%)',
    above_ma20_counted: '20일선 판정 종목 수',
    above_ma50_counted: '50일선 판정 종목 수',
    above_ma200_counted: '200일선 판정 종목 수',
    new_high_count: '신고가 종목',
    new_low_count: '신저가 종목',
    new_high_pct: '신고가 비율(%)',
    new_low_pct: '신저가 비율(%)',
    net_new_high_pct: '순신고가 비율(%)',
    nh_nl_ratio: '신고/신저 비',
    new_high_low_counted: '신고·신저 판정 종목 수',
    high_low_window: '신고·신저 기간',
    concentration_hhi: '집중도(HHI)',
    absent_at_session: '세션 결측 종목',
    corporate_action_suspect: '기업행위 의심',
    ad_corporate_action_suspect: '기업행위 의심(등락)',
    ad_missing_prior: '전일 결측(등락)',
    smoothing_sessions: '평활 세션',
    smoothing_sessions_used: '사용한 평활 세션',
    symbols_seen: '확인 종목 수',
    symbols_scanned: '스캔 종목 수',
    symbols_with_anchor_bar: '기준봉 있는 종목',
    breadth_state: '시장 폭 상태',
    composite_regime: '종합 국면',
    market_regime: '시장 국면',
    effective_manage_regime: '관리 국면',
    effective_demoted_axes: '강등된 축',
    unsupported_axes: '미지원 축',
    confidence: '신뢰도',
    posture: '자세',
    flow: '수급',
    flow_source: '수급 출처',
    kr_flow_state: '국장 수급 상태',
    index_up_breadth_down: '지수↑ · 폭↓',
    short: '단기',
    trend: '추세',
    trend_state: '추세 상태',
    vote: '투표',
    vol: '변동성',
    volatility_state: '변동성 상태',
    dd_from_high_60d_pct: '60일 고점 대비 낙폭(%)',
    ma20_dist_pct: '20일선 괴리(%)',
    ma50_dist_pct: '50일선 괴리(%)',
    ma200_dist_pct: '200일선 괴리(%)',
    ret_20d_pct: '20일 수익률(%)',
    ret_63d_pct: '63일 수익률(%)',
    adx_14: 'ADX(14)',
    atr_pct: 'ATR(%)',
    atr_percentile: 'ATR 백분위',
    rv20_annual_pct: '20일 실현변동성(연, %)',
    rv20_percentile: '실현변동성 백분위',
    change: '전일 대비',
    change_pct: '등락률(%)',
    current: '현재값',
    plausibility_note: '타당성 메모',
    suspect: '의심',
    suspect_reason: '의심 사유',
    effective_anchor: '적용 기준일',
    requested_anchor: '요청 기준일',
    measurement_contract: '측정 계약',
    horizon_days: '보는 기간(일)',
    min_abs_t: '최소 |t|',
    min_observations: '최소 관측 수',
    observation_unit: '관측 단위',
    window_sessions: '창 세션 수',
    stale: '지연',
    data_sources: '데이터 출처',
    investor_flow: '투자자 수급',
    kospi: '코스피',
    kosdaq: '코스닥',
    kospi_bar_count: '코스피 봉 수',
    kosdaq_bar_count: '코스닥 봉 수',
    vkospi: 'VKOSPI',
    rows: '행',
  },
  // ── §16 러너 원천(Rust 커널 어휘 — 골든 rust/stock-host/tests/fixtures/runtime/golden 과 커널 enum 에서) ──
  candidateState: {
    DISCOVERED: '발견',
    OBSERVING: '관찰',
    SCENARIO_READY: '시나리오 준비',
    CLOSED: '종결',
  },
  entryState: {
    WATCH: '진입 감시',
    ARMED: '진입 조건 대기',
    TRIGGERED: '진입 신호',
    ORDER_PENDING: '주문 대기',
    ACTIVE: '보유 중',
  },
  terminal: {
    HORIZON_EXPIRED: '기간 만료',
    STRUCTURE_LOST: '구조 이탈',
    EVIDENCE_STALE: '근거 낡음',
    THESIS_INVALIDATED: '논지 무효',
    GRADE_DEMOTED: '등급 강등',
    SUPERSEDED: '다른 후보로 대체',
    LOT_CLOSED: '포지션 종료',
  },
  // 미진입 사유 9개의 정본 = 사유 레지스트리 `no_trade`(REGISTRY_OWNER) — 여기는 레지스트리에 아직 없는 철자만.
  noTrade: {
    /** 후보 why_not 표지만(C3 사다리 0027a1d5) — 미진입 사유 코드는 ENTRY_NOT_TRIGGERED 그대로. */
    ENTRY_HELD: '진입 신호가 나왔지만 하락 압력이 강해 보류 중',
  },
  counterfactual: {
    POLICY_COUNTERFACTUAL: '정책 판단',
    CAPITAL_COUNTERFACTUAL: '자본 판단',
    EXECUTION_COUNTERFACTUAL: '집행 판단',
  },
  dataQuality: {
    HEALTHY: '정상',
    DEGRADED: '저하',
    STALE: '지연',
    MISSING: '없음',
    UNSUPPORTED: '미지원',
    CONFLICTED: '원천 충돌',
  },
  lifecycle: {
    STARTING: '기동 중',
    RECOVERING: '복구 중',
    READY: '준비 완료',
    DEGRADED: '저하',
    DRAINING: '정리 중',
    STOPPED: '정지',
  },
  supervisorPhase: {
    STARTING: '기동 중',
    SERVING: '가동',
    DRAINING: '정리 중',
    STOPPING: '멈추는 중',
    STOPPED: '정지',
    FAILED: '실패',
  },
  positionPhase: {
    OPEN: '보유',
    REDUCING: '일부 청산 중',
    EXITING: '전량 청산 중',
    CLOSED: '청산 완료',
    UNKNOWN_RECOVERY: '확인 필요(복구)',
  },
  sleeve: {
    SWING: '스윙',
    ACCUMULATE: '적립',
  },
  /** §16 목표 측정 — 주간 수익이 정민님 목표 밴드(주 10–30 %)의 어디인가(서버 `band_of`). */
  measureBand: {
    BELOW: '목표 아래',
    IN: '목표 안',
    ABOVE: '목표 위',
  },
  /** §16 목표 측정 — 값이 없는 원인 코드(서버 `measure.rs` Gap, 사유의 `cause`)와 호가 깊이 원인(`BOOK.DEPTH`). */
  measureCause: {
    NO_NAV_POINT: '세션 마감 NAV 점 없음',
    NO_PRIOR_WEEK_POINT: '앞 주 마감 점 없음',
    NAV_NOT_POSITIVE: '시작 NAV 0 이하',
    VALUATION_NAV_MISSING: '평가액 NAV 없음',
    NO_CLOSED_LOT: '닫힌 lot 없음',
    TOTAL_NOT_POSITIVE: '순실현 합 0 이하',
    FILL_TIMES_UNREADABLE: '체결 시각 못 읽음',
    NO_R: '1R 없음',
    NO_WIN: '이긴 lot 없음',
    NO_LOSS: '진 lot 없음',
    AXIS_NOT_STAMPED: '표지 전 lot',
    ADV_ABSENT: 'ADV 없음',
    BOOK_DEPTH_LAKE_UNREADABLE: '호가 lake 못 읽음',
    BOOK_DEPTH_MISSING: '결정 시각 호가 없음',
    CAPTURE_NOT_PRODUCED: '놓친 급등주 생산자 미가동',
  },
  /** §16 재보정 단계 상한의 확신도(가중 문헌 §4-0-5). */
  measureConfidence: {
    STRONG: '강',
    MEDIUM: '중',
    WEAK: '약',
  },
  /** §16 B 놓친 급등주 — 러너가 그날 그 종목과 어디까지 갔나(생산자 `stock_analysis::capture::Stage`). */
  captureStage: {
    NONE: '후보 없음',
    CANDIDATE: '후보',
    WATCH: '진입 대기',
    ENTRY: '그날 진입',
    HELD: '보유 중',
  },
  /** §16 R 구간 축의 구간 코드(서버 `measure.rs` `interval_of`) — f 는 점수표의 정규화 값, 52주는 고점 대비 종가. */
  measureBucket: {
    F_0_33: 'f 0–⅓',
    F_33_67: 'f ⅓–⅔',
    F_67_100: 'f ⅔–1',
    F_0_25: 'f 0–0.25',
    F_25_50: 'f 0.25–0.5',
    F_50_75: 'f 0.5–0.75',
    F_75_100: 'f 0.75–1',
    NEW_HIGH: '신고가(고점 이상)',
    WITHIN_5: '고점 5 % 안',
    WITHIN_15: '고점 5–15 %',
    BELOW_15: '고점 15 % 넘게 아래',
    NO_BAND_AT_E: 'E 에 존 없음',
  },
  /** §16 B 놓친 원인을 읽은 곳(생산자 `cause_source`). */
  captureSource: {
    NO_TRADE: '미진입 기록',
    RUNNER_OBSERVATION: '러너 관측',
    SETUP_SCAN: '셋업 판정',
    RUNNER_NOT_RUNNING: '러너 미가동',
    RUNTIME_UNREADABLE: '러너 기록 못 읽음',
  },
  /** LIVE-12 기업행동 재기준 상태(stock_position RebaseStatus). */
  /** 셋업 이름(STR-31 — `stock_data::screen::setups` 코드, 이름 = 셋업 연구 docs/research/2026-10-04-scan-setups §2·§3). */
  setup: {
    A1_52W_HIGH: '52주 신고가 근접 돌파',
    A2_BOX_BREAKOUT: '박스 돌파',
    A3_CUP_HANDLE: '컵앤핸들 돌파',
    A3_VCP: 'VCP 돌파',
    A3_DOUBLE_BOTTOM: '쌍바닥 돌파',
    A3_FLAT_BASE: '플랫 베이스 돌파',
    A4_TIGHT_AFTER_MOVE: '상승 뒤 타이트 조정 돌파',
    A5_HIGH_TIGHT_FLAG: '하이 타이트 플래그',
    A6_DONCHIAN_20: '20일 채널 돌파',
    A7_DONCHIAN_55: '55일 채널 돌파',
    A8_STAGE2_WEEKLY: '주봉 2단계 돌파',
    A9_CONVERGING_LINES: '수렴형 추세선 돌파',
    B1_PIVOT_RETEST: '피벗 리테스트',
    B2_FLIP_RETEST: '저항→지지 전환 리테스트',
    C1_HOLY_GRAIL: 'ADX 추세 20일선 눌림',
    C2_EMA10_PULLBACK: '10일 지수선 눌림',
    C2_EMA21_PULLBACK: '21일 지수선 눌림',
    C3_SMA50_FIRST_TOUCH: '50일선 첫 터치',
    C4_SUPPORT_ZONE: '지지존 분할 매수',
    C5_H2_PULLBACK: '일봉 H2 눌림',
    C6_SURGE_PULLBACK: '급등 뒤 눌림',
    D1_BOX_BOTTOM: '박스 하단 리테스트',
    D2_CONFLUENCE_ZONE: '존 중첩 분할 매수',
    D3_DOWNTREND_SUPPORT_LADDER: '하락추세 지지선 분할 매수',
    E1_SPRING: '와이코프 스프링',
    E2_FAILED_BREAKDOWN: '실패한 하향 이탈 회복',
    E3_CRR_RECLAIM: '투매 소진 리클레임',
    E4_RSI2_OVERSOLD: '상승추세 속 RSI(2) 과매도',
    F1_EPISODIC_PIVOT: '에피소딕 피벗',
    F2_POST_GAP_PULLBACK: '갭 뒤 첫 이평 되돌림',
    F3_GAPDOWN_RECLAIM: '갭다운 리클레임',
  },
  /** 셋업 진입 타이밍(STR-31 §4 — 짧은·긴 표기 모두). 러너가 어떻게 들어가는지를 한 문장으로. */
  setupTiming: {
    T1: '개장 범위 돌파(개장 5–30분 안)',
    T1_OPEN_RANGE: '개장 범위 돌파(개장 5–30분 안)',
    T2: '장중 진입선 돌파',
    T2_LINE_CROSS: '장중 진입선 돌파',
    T3: '종가 확인 뒤 다음 세션 진입',
    T3_CLOSE_CONFIRM: '종가 확인 뒤 다음 세션 진입',
    T4: '진입선 지정가 대기',
    T4_LIMIT_AT_LINE: '진입선 지정가 대기',
    T5: '신호봉 고가 돌파',
    T5_SIGNAL_BAR: '신호봉 고가 돌파',
    T6: '종가 진입(준비 뒤 첫 세션 한 번)',
    T6_AT_CLOSE: '종가 진입(준비 뒤 첫 세션 한 번)',
  },
  setupArchetype: {
    BREAKOUT: '돌파',
    RETEST: '리테스트',
    PULLBACK: '눌림',
    SUPPORT: '지지',
    REVERSAL: '반전',
    EVENT: '이벤트',
  },
  /** 셋업이 먹이는 플레이북(STRATEGY §3-2b)·패키지. */
  setupPlaybook: {
    S03S: '스윙 눌림 매수(S03S)',
    S03s: '스윙 눌림 매수(S03S)',
    S04: '스윙 돌파(S04)',
    S06: '스윙 추세 추종(S06)',
    S07: '이벤트 갭 메우기(S07)',
    S08: '이벤트 연속(S08)',
    S09: '가치 눌림 매수(S09)',
    S10: '와이코프 스프링(S10)',
    S04_SWING_BREAKOUT: '스윙 돌파(S04)',
    S04_SWING_RETEST: '스윙 리테스트(S04)',
    S03S_SWING_PULLBACK_BUY: '스윙 눌림 매수(S03S)',
    S06_SWING_TREND_FOLLOW: '스윙 추세 추종(S06)',
    S09_VALUE_PULLBACK_BUY: '가치 눌림 매수(S09)',
    S10_WYCKOFF_SPRING: '와이코프 스프링(S10)',
    S07_EVENT_GAP_FILL: '이벤트 갭 메우기(S07)',
    S08_EVENT_CONTINUATION: '이벤트 연속(S08)',
  },
  /** 셋업 상태(차트 겹침 — 형성 뒤 5세션까지). 버킷은 setupBucket, 러너 연결은 setupRunner. */
  setupState: {
    READY: '성립 중 — 마지막 봉까지 셋업 유지',
    TRIGGERED: '체결 — 마지막 판정 뒤 5봉 안에 진입선 채워짐',
    INVALIDATED: '무효 — 대기 중 무효선 아래 마감 또는 하드 손절 닿음',
    EXPIRED: '만료 — 체결·무효 없이 셋업이 끝남',
  },
  /** 셋업 버킷(서버 — 다음 세션 준비 / 무효선까지 관찰) — 요약·거름의 짧은 말. */
  setupBucket: {
    READY: '준비',
    WATCH: '관찰',
  },
  /** 셋업 검색의 러너 연결(facets `runner`). */
  setupRunner: {
    HELD: '러너 후보 있음',
    NONE: '러너 후보 없음',
  },
  /** 셋업 선·상자의 역할. */
  setupRole: {
    UPPER: '위 선',
    LOWER: '아래 선',
    ENTRY: '진입선(E)',
    INVALIDATION: '무효선 X(종가 기준)',
    HARD_STOP: '하드 손절 H(장중 즉시)',
    MA: '이동평균',
    BASE: '베이스',
    BOX: '박스',
    FLAG: '플래그',
    ZONE: '존',
    RANGE: '범위',
    GAP: '갭',
  },
  /** 러너 적격 표지(서버 우선순위 순, 첫째를 크게) — 차트 범례·툴팁의 문장. */
  setupEligibility: {
    RUNNER_GATE_EXCLUDED: '러너 관문 제외 — 러너가 이 세션에 이 종목을 유니버스 관문에서 뺌(사유는 러너 원문)',
    OUTSIDE_RUNNER_UNIVERSE: '러너 유니버스 밖 — 배포 설정에 없는 종목이라 러너가 보지 않음',
    PRICE_BREAK_OR_GAP_IN_WINDOW: '판정 창에 가격 단절 또는 20일 넘는 공백 — 레이크·러너 규칙상 판정하지 않는 창(옛 서버)',
    PRICE_BREAK_UNADJUSTED: '보정되지 않은 가격 단절 뒤 봉이 60 미만 — 레이크·러너 규칙상 판정하지 않음',
    SESSION_GAP_OVER_20D: '20일 넘는 거래 공백(정지) 뒤 봉이 60 미만 — 레이크·러너 규칙상 판정하지 않음',
    BARS_SHORT_FOR_SETUP: '상장·이력 봉이 판정 최소(60)에 못 미침 — 레이크·러너 규칙상 판정하지 않음',
    NOT_CANDIDATE_SHAPED: '후보 모양 아님(러너가 다루지 않음) — 준비 ∧ 진입선 근접인 쌍만 러너가 발굴함',
    ELIGIBLE: '러너 관문 통과 — 러너가 이 세션에 이 종목을 관문에서 받아들임',
  },
  /** 같은 표지의 짧은 말 — 표 칸·칩에(문장은 툴팁). */
  setupEligibilityShort: {
    RUNNER_GATE_EXCLUDED: '러너 관문 제외',
    OUTSIDE_RUNNER_UNIVERSE: '러너 유니버스 밖',
    PRICE_BREAK_OR_GAP_IN_WINDOW: '판정 창 단절',
    PRICE_BREAK_UNADJUSTED: '가격 단절 뒤 봉 부족',
    SESSION_GAP_OVER_20D: '거래 공백 뒤 봉 부족',
    BARS_SHORT_FOR_SETUP: '이력 봉 부족',
    NOT_CANDIDATE_SHAPED: '후보 모양 아님',
    ELIGIBLE: '러너 관문 통과',
  },
  /** 러너 관문 결과(`runner_gate.status`, 02 계약 2026-10-12) — 사유 코드는 `runnerObsCode`, 원문은 `detail`. */
  runnerGateStatus: {
    EXCLUDED: '러너 관문 제외',
    ADMITTED: '러너 관문 통과',
    NOT_JUDGED: '러너 관문 판정 없음',
  },
  /** 판정 없음의 까닭(`runner_gate.not_judged`). */
  runnerGateNotJudged: {
    RUNNER_BEHIND_SESSION: '러너가 이 세션을 아직 판정하지 않음',
    NO_SIGNAL: '러너가 이 세션을 판정했지만 이 종목 신호가 관문에 오지 않음',
    SETUPS_NOT_HEALTHY: '셋업 판정 불가(사실 품질 미달) — 러너가 이 종목을 발굴에서 건너뜀',
  },
  /** 러너 시나리오 가격이 없는 까닭(`runner.levels_blank_reason`). 모르는 코드는 원문 그대로. */
  /** STR-32 §2 플레이북(`stock_strategy::playbook` Playbook.code(), c2-wp3 19f8245d). */
  playbook: {
    PB_PULL: '스윙 눌림 분할 진입',
    PB_BRK: '베이스 돌파',
    PB_BRK_PB: '돌파 후 눌림 매수',
    PB_RET: '재시험',
    PB_REV: '반전',
    PB_EVT: '이벤트',
    PB_MOM: '장중 모멘텀',
  },
  /** CAPITAL_DECISION 에 기록만 하는 값(거르지 않음 — 거절 사유가 아니다, c2 2026-10-13). */
  capitalRecorded: {
    size_mult_recorded_only: '곱수 축 — 기록만(수량에 곱하지 않음)',
    rr_below_floor: '손익비 하한 아래',
    spread_above_cap: '호가 스프레드 상한 위',
    spread_bp: '호가 스프레드(bp)',
    setup_cap_reached: '셋업 상한 도달',
  },
  runnerLevelsBlank: {
    SCENARIO_NOT_BUILT: '러너 시나리오 전 — 러너 가격 아직 없음',
  },
  /** 레이크 셋업 스캔 게시(블록 `lake_listing` — 러너 관문 아님): 범례 꼬리 한 줄. */
  lakeListing: {
    LISTED: '레이크 셋업 스캔에 실림',
    BELOW_LIQUIDITY_FLOOR: '레이크 하한 미달 — 셋업 검색 표에 없음',
  },
  /** 같은 게시 표지의 뜻(툴팁). */
  lakeListingDetail: {
    LISTED: '마지막 세션이 셋업 사실의 유동성 하한을 넘어 레이크가 이 종목을 실음',
    BELOW_LIQUIDITY_FLOOR:
      '마지막 세션의 20일 평균 거래대금이 셋업 사실의 하한(KR 50억 원 · US 1,000만 달러) 아래라 레이크 셋업 스캔이 이 종목을 싣지 않음 — 러너 판정과는 별개(러너는 하한을 쓰지 않음)',
  },
  /** 셋업 피벗 이름표(scan-setups `.3` PivotLabel — 차트 봉 아래 작은 원의 글). */
  setupPivot: {
    HIGH_52W: '52주 고점',
    PIVOT: '피벗(매수점)',
    BASE_LOW: '베이스 저점',
    BASE_HIGH: '주봉 베이스 고점',
    HANDLE_LOW: '손잡이 저점',
    CUP_LOW: '컵 바닥',
    NECKLINE: '넥라인',
    SUPPORT: '지지 저점',
    PRIOR_LOW: '상승 전 저점',
    POLE_LOW: '깃대 저점',
    FLAG_HIGH: '깃발 고점',
    FLAG_LOW: '깃발 저점',
    CHANNEL_HIGH: '채널 고점',
    CHANNEL_LOW: '채널 저점',
    SWING_HIGH: '스윙 고점',
    SWING_LOW: '스윙 저점',
    BREAKOUT: '돌파 종가',
    SIGNAL: '신호봉 고가',
    SURGE_DAY: '급등일 저가',
    SPRING_LOW: '스프링 저점',
    BREAKDOWN: '하향 이탈 저점',
    RECLAIM_REF: '되찾은 스윙 저점',
    GAP_DAY: '갭 날 저가',
    RECENT_LOW: '최근 저점',
  },
  /** 러너 관측(`ui.runtime_observations.v1` kind — 정합 4). */
  runnerObs: {
    UNIVERSE_EXCLUDED: '유니버스 제외',
    ADD_BLOCK: '추가 매수 차단',
    ESCALATION: '사람 확인 필요',
    FOCUS: '주목 구간',
    SKIPPED_DRAFT: '건너뛴 계획 초안',
    PAPER_NOTE: '모의 계좌 메모',
    PAPER_NOT_READY: '모의 계좌 준비 전',
    UNOWNED_INTENT: '주인 없는 주문 사건',
    CANDIDATE_CLOSED: '후보 종결',
    WEAKENED: '시나리오 약화',
    KR_LIQUIDITY_FLOOR: '국장 유동성 하한',
    KR_X1_FLOOR: '국장 X-1 하한',
    SESSION_INPUTS: '세션 입력',
    PRODUCER_REFUSAL: '생산자 거부',
    RECORDER: '기록기',
  },
  /** 러너 관측 행의 사유 코드(러너가 쓰는 원 코드 — 모르는 코드는 원문 그대로). */
  runnerObsCode: {
    DISCLOSURE_BLOCK: '공시 차단(A11)',
    DISCLOSURE_UNKNOWN: '공시 판정 불가(A11)',
    DESIGNATION_BLOCK: '지정 종목 차단',
    DESIGNATION_UNKNOWN: '지정 여부 판정 불가',
    CORPORATE_ACTION_UNRESOLVED: '기업행동 미해결(LIVE-12)',
    CORPORATE_ACTION_REFUSED: '기업행동 거부',
    CORPORATE_ACTION_PENDING: '기업행동 대기',
    CORPORATE_ACTION_SUSPECTED: '기업행동 의심',
    PAPER_UNIVERSE_NOT_READY: '모의 유니버스 준비 전',
    PAPER_NOT_TRADABLE: '모의 거래 불가 종목',
    BELOW_LIQUIDITY: '20세션 평균 거래대금 하한 미달',
    BELOW_MARKET_CAP: '시총 하한 미달',
    DESIGNATED: '지정 종목',
    NOT_READY: '판정 준비 전',
    FOCUS_ENTER: '구간 진입',
    FOCUS_EXIT: '구간 이탈',
    HARD_STOP: '하드 손절선',
    INVALIDATION: '무효선',
    LADDER: '사다리 다리',
    TAKE_PROFIT: '익절 단',
    TRIGGER: '트리거',
    ZONE_BOUNDARY: '존 경계',
    NONE: '없음',
  },
  /** 러너 게이트 미리보기의 판정 갈래(`ui.runtime_gates.v1` · 정합 5) — 지금 트리거되면 계획기가 무엇이라 하는지(혼자 · 중재 전). */
  gateVerdict: {
    REFUSED: '막힘',
    PASS: '통과(중재 전)',
    NOT_PREVIEWED: '미리보기 안 됨',
  },
  /** 계획기 게이트 번호(`plan.rs` Gate::code) — 막은 자리. */
  gateNumber: {
    '2': '계좌 게이트',
    '3': '종목 게이트',
    '4': '크기 게이트',
    '4T': '목표 비중 크기',
    '5': '유동성 게이트',
    '6': '주문 출구 여유',
  },
  /** 미리보기를 하지 못한 까닭(`gate_preview.rs` NOT_PREVIEWED_CODES). */
  gateNotPreviewed: {
    NO_WAITING_DECISION: '이 러너 프로세스의 대기 판단 아직 없음(재기동 뒤 다음 판단까지)',
    QUEUED: '다음 미리보기 차례(한 번에 판정하는 수 상한)',
    PACKAGE_NOT_ACTIVE: '패키지가 활성 집합에 없음 · 다른 판본',
    PACKAGE_NOT_STEPPING: '스캔이 이 패키지를 돌리지 않음(활성 아님 · 준비 안 됨)',
    SCAN_DATA_NOT_READY: '스캔 보류 — 필수 데이터 준비 안 됨',
    NO_MARKET_FACT: '대기 판단이 시장 사실을 읽지 않음',
    NO_VIEW: '종목 뷰 없음',
    FACTS_UNREADABLE: '종목 사실 판독 불가',
    ACCOUNT_UNREADABLE: '계좌 뷰 판독 불가',
    DRAFT_REFUSED: '진입 초안 거부',
    PLAN_REFUSED: '계획기 묶음 거부(게이트 0)',
  },
  /** 계획기 조건의 앞 코드(`plan.rs` 의 `CODE: …` — 코드 없는 문장은 원문만). */
  gateCondition: {
    TRUTH_MISSING: '브로커 진실 없음(대조 기록 없음)',
    TRUTH_LAPSED: '브로커 진실 유효 시간 지남',
    TRUTH_DIVERGED: '브로커 진실 불일치',
    TRUTH_RECOVERING: '브로커 진실 복구 중',
    TRUTH_UNREADABLE: '브로커 진실 판독 불가',
    INSTRUMENT_HELD: '이미 보유한 종목',
    INSTRUMENT_WORKING: '이 종목 매수 주문 진행 중',
    INSTRUMENT_TAKEN: '같은 묶음에서 먼저 배정된 종목',
    STOP_TOO_WIDE: '손절 폭 상한 초과',
    DISCLOSURE_BLOCK: '공시 차단(A11)',
    DISCLOSURE_UNKNOWN: '공시 판정 불가(A11)',
    DESIGNATION_BLOCK: '지정 종목 차단(A16)',
    DESIGNATION_UNKNOWN: '지정 여부 판정 불가(A16)',
    SETUP_CAP_REACHED: '셋업 동시 보유 상한',
    NO_INVALIDATION_LINE: '무효선 없음',
    ALREADY_CROSSED_ANCHOR: '기준선을 이미 넘음',
    INSIDE_INVALIDATION: '무효선 안쪽',
    OUTBOX_BACKPRESSURE: '주문 출구 여유 없음',
    VI_ACTIVE: 'VI 발동 중',
    VI_RESUME_HOLD: 'VI 해제 직후 대기',
    VI_UNKNOWN: 'VI 상태 판정 불가 — 러너가 VI 신호를 관측하지 못함',
    SAFETY_DENY: '안전 거부',
    CAPITAL_DENY: '자본 거부',
    MARKET_MISMATCH: '시장 불일치',
    SCALE_MISMATCH: '가격 단위 불일치',
    UNSUPPORTED_RISK_BUDGET: '지원하지 않는 위험 예산',
    UNSUPPORTED_CAPITAL_POLICY: '지원하지 않는 자본 정책',
    UNSUPPORTED_ACCUMULATION_PLAN: '지원하지 않는 축적 계획',
    ACCUMULATE_UNMANAGED: '축적 관리 밖',
  },
  rebaseStatus: {
    PROVISIONAL: '잠정(브로커 보유 수량 대기)',
    CONFIRMED: '확정',
  },
  killState: {
    CLEAR: '해제',
    ENGAGED: '작동',
    // 러너 제어 판독(runtime.sqlite, 러너와 같은 판독기): 기록 없음 = 계좌 개설 상태 · 판독 불가 = 러너가 킬로 취급.
    ABSENT: '기록 없음',
    UNREADABLE: '판독 불가(킬로 취급)',
  },
  family: {
    F01_TREND_CONTINUATION: '추세 지속',
    F02_BREAKOUT_CONTINUATION: '돌파 지속',
    F03_BREAKOUT_FAILURE: '돌파 실패',
    F04_PULLBACK_CONTINUATION: '눌림 뒤 지속',
    F05_STRUCTURAL_BREAKDOWN: '구조 붕괴',
    F06_REVERSAL: '반전',
    F07_RANGE_STATE: '박스권',
    F08_RECLAIM_RECOVERY: '되찾기 회복',
    UNRESOLVED: '미판정',
  },
  horizon: {
    INTRADAY: '당일',
    DAYS: '며칠',
    WEEKS: '몇 주',
    MONTHS: '몇 달',
  },
  discoveryAxis: {
    STRUCTURAL: '구조',
    QUALITY: '품질',
    ANOMALY: '이상 움직임',
  },
  side: {
    BUY: '매수',
    SELL: '매도',
  },
  orderState: {
    INTENT: '의도',
    PREFLIGHT: '사전 점검',
    SUBMITTED: '제출',
    ACK: '접수',
    PARTIAL: '부분 체결',
    PENDING_CANCEL: '취소 대기',
    FILLED: '체결',
    CANCELLED: '취소',
    REJECTED: '거부',
    UNKNOWN_RECOVERY: '확인 필요(복구)',
  },
  reservation: {
    REQUESTED: '요청',
    PREPARED: '준비',
    SUBMITTING: '제출 중',
    BROKER_ACK: '브로커 접수',
    PARTIAL: '부분',
    UNKNOWN: '주문 결과 미확정 — 브로커 대조(복구) 대기',
    RECOVERY_LOCK: '복구 잠금',
    HARD_RESERVED: '확정 예약',
    CONDITIONAL_CLAIM: '조건부 청구',
    OPPORTUNISTIC: '여유 자본',
  },
  runtimeSource: {
    READY: '준비됨',
    NOT_READY: '준비 안 됨',
    NOT_CONFIGURED: '배포 미지정',
  },
  alertSeverity: {
    INFO: '알림',
    WARN: '경고',
    CRITICAL: '위험',
    PAGING: '호출',
  },
  alertState: {
    OPEN: '열림',
    ACKED: '확인됨',
    MUTED: '숨김',
    RESOLVED: '해소',
  },
  deploymentState: {
    ACTIVE: '신규 진입 허용',
    NO_NEW: '신규 진입 없음',
    RETIRED: '퇴역',
  },
  service: {
    STOCK_RUNTIME: '러너(stock-runtime)',
    STOCK_EXECD: '집행(stock-execd)',
    STOCK_SURFACE: '표면(stock-surface)',
    STOCK_STREAM: '수집기(stock-stream)',
  },
  clock: {
    HEALTHY: '정상',
    UNKNOWN: '미측정',
    SKEWED: '어긋남',
    STALE: '측정 낡음',
  },
  readiness: {
    SCHEMA_MIGRATION_DONE: '스키마 확인',
    STATE_RECOVERED: '상태 복구',
    CALENDAR_LOADED: '달력 적재',
    COMMON_TRUTH_HEALTH: '공통 사실 건강',
    EXECD_HANDSHAKE: 'execd 연결',
    CREDENTIAL_HEALTH: '자격 증명',
    BROKER_READ: '브로커 조회',
    RECONCILE: '대사',
    EXECUTION_MODE_LOADED: '실행 모드 적재',
    NO_STATEMENT: '보고 없음',
    REFUTED: '반증됨',
  },
  tapeKind: {
    CANDIDATE_TRANSITION: '후보 전이',
    SCENARIO_REVISION: '시나리오 개정',
    ENTRY_PM_INTENT: '진입·관리 의도',
    CAPITAL_DECISION: '자본 결정',
    ORDER_INTENT: '주문 의도',
    FILL: '체결',
    POSITION_MUTATION: '포지션 변경',
    OUTCOME: '결과',
  },
  /** 러너가 결정 링크에 각인하는 수의 이름(composition plan.rs·manage.rs "Tape links") — 사전에 없는 이름은 원 label 그대로 보인다. */
  tapeNumber: {
    // 5a 섹터 맥락(derive_sector.rs, 기록만 — 가중 0): 결정 링크의 섹터 표지.
    sector_rows_basis: '섹터 행 기준(지수 · 구성 종목)',
    sector_trend: '섹터 지수 추세',
    sector_index: '섹터 지수',
    sector_index_vs_sma200_pct: '섹터 지수의 200일선 대비(%)',
    sector_vs_market_pp: '섹터 − 시장 수익률(63세션, %p)',
    qty: '수량',
    limit: '지정가',
    price: '가격',
    requested: '요청 금액',
    granted: '배정 금액',
    budget_1r: '1R 예산(손절 때 잃는 금액)',
    final_mult: '최종 사이징 곱수',
    vol_mult: '변동성 곱수',
    regime_mult: '레짐 곱수',
    overheat_mult: '과열 곱수',
    macro_mult: '매크로 일정 곱수',
    adv_cap_qty: '평균 거래대금 상한 수량',
    adv: '평균 거래대금',
    spread: '호가 스프레드',
    vi: 'VI 상태',
    fee_budget: '수수료 예산',
    stop: '손절가',
    qty_after: '바뀐 뒤 수량',
    stop_after: '바뀐 뒤 손절가',
    forecast_score: '예측 점수',
    projected_stop_full_fill: '전량 체결 때 손절가',
    x_line: '무효화선 X',
    planned_qty: '계획 수량(3차까지)',
    planned_notional: '계획 금액(3차까지)',
    planned_risk: '계획 위험 금액(3차까지)',
    x_judged_print: 'X 판정 가격',
    x_actual_close: 'X 실제 종가',
    x_close_gap_bp: 'X 판정·종가 차이(bp)',
    realized_vol_annual_pct: '벤치마크 실현변동성(연율 %)',
    rsi_14: '일봉 RSI(14)',
    regime: '레짐(코스피 추세)',
    designation: '투자 지정(관리·경고·정지 등)',
    supports: '아래 지지선',
    supports_below: '아래 지지선 수',
    planned_rungs_main: '계획 본 진입 칸 수',
    planned_rungs_ladder: '계획 사다리 칸 수',
    conditional_claim: '조건부 배정(사다리 칸 — 현금 잠금 없음)',
    pm_reason: '손절 상향 사유',
    rs_benchmark: '상대강도 기준 지수',
    tiers_alignment: '구조 계층 정렬(주봉·일봉·1시간·15분)',
    zone_hold_at_e_basis: '진입가 띠 버팀 점수의 출처',
    leg2_hold: '2번 다리 띠 버팀 점수(0~1, 0.5 초과 = 반등 우세)',
    leg3_hold: '3번 다리 띠 버팀 점수(0~1, 0.5 초과 = 반등 우세)',
    leg4_hold: '4번 다리 띠 버팀 점수(0~1, 0.5 초과 = 반등 우세)',
    pm_level: '관리 기준가(틱 정렬 전)',
    score_raw_high52w_nearness: '52주 고가 근접도 원값(1 초과 = 신고가)',
    no_news_window_from: '무공시 구간 시작일(yyyymmdd)',
    no_news_window_through: '무공시 구간 끝(직전 닫힌 세션, 당일 제외)',
  },
  /** §15 존 기계가 요청한 불타기(러너 pm.rs ZONE_ADD_*_CODE) — 불타기를 하거나 가격이 돌파한 띠 하단 아래로 오면 거둔다. */
  zoneAdd: {
    PM_ADD_ZONE_BREAKOUT: '저항 존 돌파 뒤 불타기 요청',
    PM_ADD_ZONE_RETEST: '돌파한 존의 되돌림 확인 뒤 불타기 요청',
  },
  /** §15 존 기계가 행동 없이 기록만 한 사건(러너 manage.rs `noted`, de A5). */
  zoneNoted: {
    ZONE_REJECT_BEFORE_START: '존 기계 시작 전(다리 남음·돌파 전)의 띠 거부 — 기록만 하고 행동 안 함',
  },
  /** 결정 링크의 표지(값이 아닌 상태 — label 접미사 _not_ready·_unobserved·_absent). */
  tapeState: {
    NOT_READY: '입력 준비 안 됨',
    UNOBSERVED: '관측 못 함',
    ABSENT: '값 없음',
  },
  /** 값 없음 표지의 사유(label `<대상>_absent_<사유>` — 러너 plan.rs SUPPORTS_*). */
  tapeReason: {
    // 5a 섹터 맥락의 부재 원인(`<표지>_missing__<코드>` — 수치는 그 원인의 수: 보유 봉 · 섹터 수 …).
    SECTOR_UNMAPPED: '종목에 섹터(KR 은 업종 코드)가 없어 섹터 지수를 고르지 못함',
    SECTOR_BASIS_NOT_DECLARED: '시장의 섹터 지수 표가 지수를 선언하지 않음',
    SECTOR_BASIS_NOT_APPROVED: '섹터 지수 표가 승인 전',
    SECTOR_BASIS_UNNAMED: '이 섹터에 대응하는 지수가 표에 없음(미장 Miscellaneous 등)',
    SECTOR_BASIS_REFUSED: '섹터 지수 창을 읽지 못함(창 거부)',
    SECTOR_BASIS_SHORT: '섹터 지수 봉 부족(수치 = 보유 봉, 0 = 레인·백필 없음)',
    SECTOR_BASIS_STALE: '섹터 지수가 낡음',
    SECTOR_BASIS_D1_MISSING: '섹터 지수 일봉 없음',
    SECTOR_BASIS_NOT_POSITIVE: '섹터 지수 값이 양수가 아님',
    SECTOR_TREND_UNDECIDED: '섹터 추세를 정하지 못함(수치 = 창의 봉)',
    MARKET_BASIS_SHORT: '시장 기준 지수 봉 부족',
    MARKET_BASIS_STALE: '시장 기준 지수가 낡음',
    MARKET_BASIS_REFUSED: '시장 기준 지수 창을 읽지 못함(창 거부)',
    MARKET_BASIS_D1_MISSING: '시장 기준 지수 일봉 없음',
    SECTOR_RS_TOO_FEW_SECTORS: '섹터 상대강도를 셀 섹터 수 부족(수치 = 섹터 수)',
    NON_FINITE: '값이 유한하지 않음(계산 불가)',
    INDEX_D1_MISSING: '지수 일봉 없음',
    D1_HISTORY_SHORT: '일봉 이력 부족',
    NO_KEY_LEVELS: '일봉 핵심 레벨이 아직 없음',
    UNREADABLE: '현재가 아래 레벨을 읽지 못함',
    NONE_BELOW: '현재가 아래 구조 레벨 없음',
    UNSTATED: '사유 미기재',
  },
  /** 원핫 label 의 범주(러너 plan.rs 사이징 regime_<상태> · manage.rs 플레이북 손절 상향 pm_reason_<코드>). */
  tapeCategory: {
    // 5a 섹터 행 기준(sector_rows_basis_<index|members>) — 섹터 지수 id(sector_index_<id>)는 id 그대로 보인다.
    INDEX: '섹터 지수',
    MEMBERS: '구성 종목 합성',
    BULL: '상승',
    SIDEWAYS: '횡보',
    BEAR: '하락',
    PM_BREAKEVEN_1R: '1R 도달 — 본절(왕복 비용 포함)',
    PM_BREAKEVEN: '본절(왕복 비용 포함)',
    PM_SWING_LOW_M3: '3분봉 스윙 저점',
    PM_SWING_LOW_M15: '15분봉 스윙 저점',
    PM_EMA10: '일봉 EMA10',
    PM_EMA21: '일봉 EMA21',
    PM_MOVING_AVERAGE: '일봉 이동평균',
    PM_ZONE_BREAKOUT: '저항 존 돌파 — 넘은 존 아래로 손절 상향',
    PM_ZONE_REJECT: '저항 존 거부 — 15분봉 스윙 저점으로 손절 조임',
    PM_INVALID_BRK_B2: '돌파 후속 없음 — 3거래일 안 피벗 + 1 ATR 위 종가 없이 피벗 아래 종가, 돌파 띠 하단으로 손절 상향',
    PM_INVALID_REV_R2: '스프링 시험 실패 — 3거래일 안 박스 하단 위 종가 없음, 스프링 저점으로 손절 상향',
    PM_INVALID_MOM_M2: '모멘텀 상실 — 15분봉 종가가 세션 VWAP 아래 ∧ RVOL 1.0 미만, 진입 봉 저가로 손절 상향',
    KOSPI: '코스피 지수',
    KOSDAQ: '코스닥 지수',
    SPY: 'SPY(S&P 500)',
    ALIGNED_UP: '전 계층 상승',
    PULLBACK_IN_UPTREND: '상승 추세 속 되돌림',
    RANGE: '박스',
    COUNTER_TREND: '추세 역행(장기 하락)',
    IN_BAND: '가격이 든 띠(러너가 하방 압력으로 계산)',
    SIDE_BAND: '아래·위 띠(레벨 엔진 게시값)',
  },
  replayMode: {
    IDEAL_PIT_REPLAY: '이상 재현',
    DELIVERY_REPLAY: '전달 재현',
    SHADOW_REPLAY: '섀도',
  },
  invalidation: {
    PRICE_STOP: '가격 손절',
    THESIS: '논지',
    CAPITAL_PLAN: '자본 계획',
    DATA_VALIDITY: '데이터 유효성',
  },
  attribution: {
    ORDER_ID: '주문 귀속',
    UNKNOWN_RECONCILED: '대사로 귀속',
  },
  // ── §19 종목분석(분석 정본 identity.corp_class · market_snapshot 세션 코드 — 골든 fixtures/analysis/golden) ──
  chartPattern: {
    ASC_TRIANGLE: '상승 삼각형',
    DESC_TRIANGLE: '하락 삼각형',
    SYM_TRIANGLE: '대칭 삼각형',
    FALLING_WEDGE: '하락 쐐기',
    PRICE_CHANNEL_UP: '상승 채널',
    PRICE_CHANNEL_DOWN: '하락 채널',
    PRICE_CHANNEL_FLAT: '횡보 채널',
    ACTIVE: '유지',
    BROKEN_UP: '위로 이탈',
    BROKEN_DOWN: '아래로 이탈',
    EXPIRED: '소멸',
  },
  exchange: {
    Y: '유가증권시장',
    K: '코스닥',
    // 국장 보드 원 코드(sector_flow.v1 행 `board` = KIS 업종 분류의 market).
    KOSPI: '코스피',
    KOSDAQ: '코스닥',
    NASDAQ: '나스닥',
    NYSE: '뉴욕증권거래소',
    AMEX: 'NYSE American',
    XKRX: '한국거래소 달력',
    XNYS: '뉴욕증권거래소 달력',
  },
  priceSession: {
    CLOSED_REFERENCE: '장 마감 참조가',
    CLOSED: '장 마감',
    REGULAR: '정규장',
    PRE: '프리마켓',
    AFTER: '애프터마켓',
    DAY: '주간 거래',
    REFERENCE: '참조가',
    LIVE: '실시간',
    CLOSE: '종가',
  },
  execMode: {
    REPLAY: '재현',
    SHADOW: '섀도',
    PAPER: '모의투자',
    LIVE_DRY_RUN: '실전 모의',
    LIMITED_LIVE: '제한 실거래',
    PRODUCTION_LIVE: '실거래',
  },
  /** IMP-80 §9 세 갈래 모의 체결(execd `execution_shadow_results.arm`). */
  arm: {
    IDEAL: '이상(지연·충격 없음)',
    REALISTIC: '현실(대표값)',
    STRESSED: '가혹',
  },
  /** U5 갈래의 끝 — 청산 사유(§7-1 규칙) · 미진입 사유 · 중단(censored) 사유. 후보 종결 사유는 원 코드로 온다. */
  entryArmReason: {
    PROTECTIVE_STOP: '손절',
    PROTECTIVE_STOP_GAP: '갭 손절(시가가 손절 아래)',
    GIVEBACK: '수익 반납 청산',
    REVERSE_SIGNAL: '역신호 청산',
    TAKE_PROFIT_1: '1차 익절',
    TAKE_PROFIT_2: '2차 익절',
    RUNNER_TRAIL: '추적 손절',
    HOLDING_LIMIT: '보유 상한',
    TIME_STOP: '시간 손절',
    OPEN_AT_OR_BELOW_STOP: '시가가 손절 이하 — 진입 안 함',
    STOP_TOO_WIDE: '손절 폭 8% 초과 — 진입 안 함',
    BELOW_ONE_SHARE: '1주 미만 — 진입 안 함',
    SERIES_GAP: '일봉 끊김(20일 초과) — 중단',
    DATA_ENDED: '일봉 끝남 — 중단',
    HORIZON_CAP: '120 세션 보유 — 중단',
    HORIZON_EXPIRED: '기간 만료 — 러너 미진입',
    STRUCTURE_LOST: '구조 이탈 — 러너 미진입',
    EVIDENCE_STALE: '근거 낡음 — 러너 미진입',
    THESIS_INVALIDATED: '논지 무효 — 러너 미진입',
    GRADE_DEMOTED: '등급 강등 — 러너 미진입',
    SUPERSEDED: '다른 후보로 대체 — 러너 미진입',
  },
  /** U5 갈래의 진입 출처. */
  entryBasis: {
    NEXT_SESSION_OPEN: '다음 세션 시가 1R',
    NEXT_SESSION_OPEN_THIRD: '다음 세션 시가 1/3R(러너 스타터 없음)',
    RUNNER_FILLS: '러너 실제 체결',
    RUNNER_STARTER_FILLS: '러너 스타터 체결만',
  },
  /** IMP-80 §5 체결 근거의 정밀도. */
  precisionTier: {
    QUOTE: '호가 근거',
    TRADE_ONLY: '체결가만',
    BAR_ONLY: '봉만',
  },
  economicBook: {
    SHADOW: '섀도 장부',
    MANUAL_TOSS: 'Toss 수동',
    AUTO_LIVE: '자동 실거래',
    MANUAL_LIVE: '수동 실거래',
  },
  intervention: {
    AUTONOMOUS: '자동 그대로',
    HUMAN_INTERVENED: '사람 개입',
    NOT_APPLICABLE: '해당 없음',
  },
  /** §17 원가 기준 장부의 칸(`allocation.components[].key`). */
  bookComponent: {
    CASH: '현금',
    RESERVED: '예약',
    DEPLOYED: '투입 원가',
    OPEN_FEE_BASIS: '보유분 수수료',
  },
  inputSnapshot: {
    FIXED: '고정 입력',
    LIVE_PROVIDER: '실시간 공급자',
  },
  // 계좌(§20 ui.account.v1) — 토스 주문 원장 FIFO 판정 · 주문 상태 · 자본 스냅샷 · 입출금.
  realized: {
    REALIZED: '실현',
    PARTIAL_MATCH: '일부만 매칭',
    UNMATCHED: '맞는 매수 없음',
    OPEN_LOT: '매수 로트',
    NOT_APPLICABLE: '해당 없음',
    OUT_OF_RANGE: '계산 범위 초과',
  },
  tossOrder: {
    FILLED: '체결',
    CANCELED: '취소',
    OPEN: '미체결',
  },
  capital: {
    OK: '정상',
    INCOMPLETE: '구성 값 부족',
    USD_CASH_UNKNOWN: 'USD 예수금 판정 불가 — 계좌 응답에 USD 예수금이 없음',
    FX_UNUSABLE: '환율 사용 불가',
    MARKET_CLOSED_CLOSE: '휴장 중 종가',
    STALE: '낡음',
    MISSING: '없음',
  },
  /** 자본 표본 판본(`capital_snapshot.*`) — 원화 환산 NAV 가 어떤 보유평가로 계산됐나. */
  capitalSchema: {
    'capital_snapshot.v1': '미장 보유 미포함(v1)',
    'capital_snapshot.v2': '미장 보유 환산 포함(v2)',
  },
  flowKind: {
    CAPITAL_DEPOSIT: '입금',
    CAPITAL_WITHDRAWAL: '출금',
  },
  // 시스템(§20 ui.data_health.v1) — 수집기 판정 · 권한 울타리 · 완결성 축.
  collector: {
    IDLE: '대기(세션 밖)',
    CONNECTING: '연결 중',
    STREAMING: '수신 중',
    FEED_STALE: '시세 끊김',
    CALENDAR_UNKNOWN: '달력 판정 없음',
    DEMAND_MISSING: '러너 요구 없음',
    DEMAND_STALE: '러너 요구 낡음',
    DEMAND_INVALID: '러너 요구 판독 불가',
    CAPACITY_BREACH: '보유 종목 시세 누락',
    SESSION_FAILED: '연결 실패 — 재시도',
  },
  fence: {
    RUST: 'Rust 러너가 매매 권한 보유(legacy 경로 차단)',
    PYTHON_LEGACY: '전환 전 — legacy 경로가 권한 보유',
  },
  completeness: {
    ok: '정상',
    gap: '결손',
    absent_data: '데이터 없음',
    absent_imprint: '기록 흔적 없음',
    absent_producer: '생산자 없음',
    partial_fill: '일부만 채움',
    stale: '지연',
    fresh: '최신',
    runner_derived: '러너 안에서 측정',
    not_measured: '러너 안에서 측정 — lake 산출물 없음',
  },
  pipelineStage: {
    scan: '스캔',
    score: '점수',
    scenario: '시나리오',
    entry: '진입',
    manage: '관리',
  },
  // ── §21 지도·자료실(골든 rust/stock-host/tests/fixtures/atlas/golden 과 생산자 어휘에서) ──
  linkKind: {
    SECTOR: '같은 업종',
    INDUSTRY: '같은 세부 업종',
    SECTOR_ETF: '같은 섹터 ETF',
    LINKED: '연계 자산',
    OK: '연결 원천 있음',
    EMPTY: '연결 없음',
    NOT_READY: '원천 준비 안 됨',
    UNSUPPORTED: '미지원',
  },
  nameStatus: {
    OK: '이름 있음',
    UNRESOLVED: '이름 미해석',
    UNASSIGNED: '분류 없음',
  },
  docKind: {
    COMPANY_REPORT: '종목 리포트',
    STRATEGY_MATERIAL: '전략 자료',
    UNKNOWN: '미분류',
  },
  knowledgeKind: {
    SYMBOL_THESIS: '종목 논지',
    SECTOR_VIEW: '섹터 관점',
    STRATEGY_NOTE: '전략 노트',
  },
  symbolConfidence: {
    HIGH: '종목 확실',
    MEDIUM: '종목 추정',
    UNMATCHED: '종목 미매칭',
  },
  lakeCoverage: {
    OK: '일봉 있음',
    NO_BARS: '일봉 없음',
    MISSING: '레이크 없음',
    UNREADABLE: '레이크 판독 실패',
  },
  relationType: {
    INDUSTRY_DEMAND_PROXY: '산업 수요 연계',
  },
  // ── §21.1 관계망 v2(골든 atlas/golden/sector_tree.json · relations_*.json) ──
  edgeKind: {
    IN_SECTOR: '섹터에 속함',
    IN_FIELD: '분야에 속함',
    CROSS_MARKET_FIELD: '국장·미장 대응 분야',
    SECTOR_ETF: '같은 섹터 ETF',
    LINKED: '연계 자산',
    SAME_ISSUER: '동일 발행사(국장↔미장)',
    SUPPLY_CHAIN: '공급망',
    CUSTOMER: '주요 고객',
    THEME: '같은 테마',
  },
  edgeStatus: {
    OK: '원천 있음',
    EMPTY: '해당 관계 없음',
    NOT_READY: '원천 준비 안 됨',
    UNSUPPORTED: '미지원',
    NO_PRODUCER: '생산자 없음',
  },
  reviewState: {
    PROPOSED: '검토 전 초안',
    REVIEWED: '검토됨',
  },
  membership: {
    FIELD: '분야',
    SECTOR_ETF: '섹터 ETF',
    US_INDUSTRY: 'NASDAQ 세부 업종',
  },
  axis: {
    SUPPORT_CONFLUENCE: '지지 합류',
    SCREENER_HIT: '스크리너 적중',
    CANDIDATE_TYPES: '후보 유형',
    PLAYBOOK_SCORE: '플레이북 점수',
    LEADERSHIP: '주도주',
  },
  origin: {
    universe: '유니버스 스캔',
    watchlist_seed: '관심종목에서',
    US_EOD_SCAN: '미장 마감 스캔',
    UNIVERSE_SCAN: '유니버스 스캔',
    WATCHLIST_SEED: '관심종목에서',
    REALTIME_SEED: '실시간 편입',
  },
  matchStatus: {
    SUPPORTED: '정합',
    REJECTED: '거부',
    VALID: '정합 판정 있음',
  },
  rejection: {
    stale_breakout: '돌파가 오래됨',
    rr_below_floor: '손익비 하한 미달',
    risk_budget_infeasible: '리스크 예산으로 불가',
    NO_TEMPLATE: '맞는 템플릿 없음',
    EXPIRED: '만료',
  },
  gate: {
    TREND_UPTREND: '상승 추세',
    VOLUME_DRYUP_PULLBACK: '눌림 거래량 감소',
    SUPPORT_CONFLUENCE: '지지 합류',
    TREND_TEMPLATE_PASS: '추세 템플릿 통과',
    TREND_TEMPLATE_PASS_OR_NEAR: '추세 템플릿 통과·근접',
    RS_LEADER: '상대강도 주도',
    BASE_BREAKOUT: '베이스 돌파',
    VOLUME_SUPPORT: '거래량 뒷받침',
    PULLBACK_TIER: '눌림 깊이',
    LEADER_RS_OR_THEME: '주도 상대강도·테마',
    SUPPLY_STREAK: '수급 연속',
    SHORT_COVER_FUEL: '숏 커버 여력',
    SUE_PREMIUM: '실적 서프라이즈 크기',
    DRIFT_DIRECTION: '추세 방향',
    MOMENTUM_52W_BREAKOUT: '52주 신고가 돌파',
    SECTOR_LEADING: '섹터 선도',
    THEME_CLUSTER_MEMBER: '테마 군집 소속',
    VOLUME_MONEY_SURGE: '거래대금 급증',
    CLOSE_STRONG: '강한 종가',
    FUND_QUALITY_STRONG: '재무 품질 강함',
  },
  // §16 러너 후보 깔때기(ui.runtime_auto.v1 funnel.stages[].stage) — 2026-09-29.
  runnerFunnel: {
    CANDIDATES: '열린 후보',
    SCENARIO_READY: '시나리오 준비',
    ARMED: '진입 조건 대기 이후',
    TRIGGERED: '진입 신호 이후',
    ORDERS_WAITING: '주문 대기',
    ORDERS_TODAY: '오늘 주문',
    FILLS_TODAY: '오늘 체결',
  },
  funnelStage: {
    UNIVERSE: '유니버스',
    FILTERED: '품질·유동성',
    SCOUT: '스카우트',
    CANDIDATE: '후보',
    UNIVERSE_FILTER: '유니버스 거름',
    SCOUT_SCORE: '스카우트 점수',
    NOT_PASSED: '기준 미통과',
    ILLIQUID: '유동성 부족',
    STALE_BARS: '봉 낡음',
  },
  thesisState: {
    READY: '준비',
    WATCHING: '관찰',
    RETIRED: '폐기',
  },
  invalidationCode: {
    trigger_level_break_intraday: '장중 트리거 레벨 이탈',
    structure_break_intraday: '장중 구조 이탈',
    rvol_collapse: '상대 거래량 붕괴',
    sector_rs_break: '섹터 상대강도 이탈',
    invalidation_line_close_break: '무효화선 X 종가 이탈',
    hard_stop_intraday_touch: '하드 손절 H 장중 터치',
    adverse_disclosure_block: '차단 악재 공시',
  },
  watchAction: {
    setup_wait: '셋업 대기',
    monitor: '지켜봄',
  },
  registration: {
    auto: '자동',
    manual: '직접',
    screener: '검색식',
  },
  classification: {
    CORE_ADMISSION: '장기 편입 후보',
  },
  factorFamily: {
    value: '가치',
    quality: '품질',
    // 국장 1층 품질 팩터군의 생산자 이름(ROE · OP/P — 가격 yield 가 섞인 대리 지표, core_screen FAMILY_QUALITY).
    quality_proxy: '품질(대리)',
    // 설계에 있으나 아직 못 채운 축(가중 0.10) — 생산자 missing_design_axes.
    'investment_asset_growth_0.10': '자산 증가율(투자) 축 10%',
    momentum: '모멘텀',
    price_yield: '가격 수익률',
    quality_non_price: '가격 무관 품질',
  },
  // core 스크린 행 표지 — 값은 있지만 그대로 믿으면 안 되는 이유(stockbot/shared/contracts/core_screen.py FLAG_*).
  coreFlag: {
    thin_liquidity: '유동성 얇음',
    annualization_tail: '연환산 꼬리(1분기 ×4 극단값)',
    consolidated_scale_suspect: '연결 매출 규모 의심(지주·유통 구조)',
    stale_fiscal_vintage: '재무 기준일 오래됨',
    ttm_incomplete: '최근 4분기 못 채움',
    bp_equity_newer_than_anchor: '자기자본 시점이 손익보다 늦음',
  },
  // core 스크린 행 결측 사유(국장 = KIS 종목 마스터·run_core_screen, 미장 = SEC companyfacts). ':' 뒤는 기간(원문 그대로).
  coreBlank: {
    kis_master_sector_unassigned: '업종 미배정(종목 마스터)',
    momentum_history_missing_or_corporate_action: '모멘텀 이력 없음(상장 짧음·기업행동)',
    recent_bars_missing_or_corporate_action: '최근 일봉 없음(거래정지·기업행동)',
    momentum_window_unusable: '모멘텀 창 사용 불가',
    liquidity_window_unusable: '유동성 창 사용 불가',
    roe_missing: 'ROE 없음',
    roe_out_of_range: 'ROE 범위 밖(자본잠식)',
    earnings_yield_ttm_unavailable: '최근 4분기 이익수익률 없음',
    operating_cash_flow_to_assets_unavailable: '총자산 대비 영업현금흐름 없음',
    total_assets_unavailable: '총자산 없음',
    ttm_revenue_unavailable: '최근 4분기 매출 없음',
    ttm_net_income_unavailable: '최근 4분기 순이익 없음',
    ttm_operating_cash_flow_unavailable: '최근 4분기 영업현금흐름 없음',
    ttm_ytd_quarters_missing: '누적 분기 빠짐(4분기 합 불가)',
    ttm_revenue_flow_basis_unverified: '매출 기간 기준 미확인',
    ttm_gross_profit_flow_basis_unverified: '매출총이익 기간 기준 미확인',
    ttm_net_income_flow_basis_unverified: '순이익 기간 기준 미확인',
    ttm_operating_cash_flow_flow_basis_unverified: '영업현금흐름 기간 기준 미확인',
    ttm_gross_profit_unavailable: '최근 4분기 매출총이익 없음',
    book_value_inputs_unavailable: '장부가 입력 없음',
    book_to_price_unavailable: '주가순자산 비율 없음',
    gross_profit_to_assets_unavailable: '총자산 대비 매출총이익 없음',
  },
  ownershipFact: {
    relation: '관계',
    shares_after: '거래 후 보유 주식',
    shares_change: '변동 주식',
    pct_after: '거래 후 지분율(%)',
    pct_change_pp: '지분율 변동(%p)',
    transaction_codes: '거래 유형',
    transaction_price: '거래 가격',
    reason: '사유',
  },
  // SEC Form 4 표 1 거래 코드(sec.gov Form 4 지침 General Instruction 8).
  secTxCode: {
    P: '장내·사적 매수',
    S: '장내·사적 매도',
    A: '보상 부여',
    M: '파생 행사·전환',
    X: '옵션 행사',
    C: '파생 전환',
    F: '세금·행사가 납부용 처분',
    G: '증여',
    D: '발행사에 처분',
    J: '기타',
  },
  exclusion: {
    family_missing: '팩터군 없음',
    net_income_missing: '순이익 없음',
    revenue_missing: '매출 없음',
    operating_profit_missing: '영업이익 없음',
    roe_missing: 'ROE 없음',
    insufficient_families: '팩터군 부족',
    sec_facts_missing: 'SEC 재무 없음',
    financials_filed_date_unknown: '재무 공시일 기록 없음',
    momentum_window_unusable: '모멘텀 창 사용 불가',
    annual_period_unavailable: '연간 기간 없음',
    sector_blank: '섹터 없음',
    period_filed_unavailable: '기간 공시일 없음',
    liquidity_window_unusable: '유동성 창 사용 불가',
    corporate_action_suspect: '기업행동 의심',
  },
  capabilityCode: {
    minute_bars: '분봉',
    premarket_bars: '장전 봉',
    opening_price: '시가',
    time_adjusted_volume: '시간 보정 거래량',
  },
  tag: {
    VOLUME_MONEY_SURGE_DETECTED: '거래대금 급증',
    GAPDOWN_RECLAIM_DETECTED: '갭하락 되찾기',
    TAIL_REVERSION_DETECTED: '꼬리 되돌림',
    NEWS_VELOCITY_SURGE: '뉴스 급증',
    TTM_SQUEEZE_FIRE_DETECTED: 'TTM 스퀴즈 발화',
    LIMIT_UP_NEAR: '상한가 근접',
    LIMIT_UP_MID: '상한가 중간',
    MPL_T3_DETECTED: '급등 뒤 3차 눌림',
    // 러너 후보 태그의 검색식 셋업(stock_strategy::candidate_tags, 가중 0 관측 — 2026-10-06). 이름 = 셋업 연구
    // docs/research/2026-10-04-scan-setups §2·§3. 발화 = 그 세션에 셋업이 걸림 · 진입권 = 준비됨 ∧ 진입선 0.5 ATR 안
    // ∧ 관찰 전용 아님(C5 H2 는 관찰 전용이라 진입권 태그가 없다).
    SCAN_SETUP_SCANNED: '검색식 셋업 판정됨',
    SETUP_A1_52W_HIGH_T2: '셋업 발화 · 52주 신고가 근접 돌파(장중 진입선 돌파)',
    SETUP_A1_52W_HIGH_T2_SHAPED: '셋업 진입권 · 52주 신고가 근접 돌파(장중 진입선 돌파)',
    SETUP_A2_BOX_BREAKOUT_T2: '셋업 발화 · 박스 돌파(장중 진입선 돌파)',
    SETUP_A2_BOX_BREAKOUT_T2_SHAPED: '셋업 진입권 · 박스 돌파(장중 진입선 돌파)',
    SETUP_D1_BOX_BOTTOM_T4: '셋업 발화 · 박스 하단 리테스트(진입선 지정가)',
    SETUP_D1_BOX_BOTTOM_T4_SHAPED: '셋업 진입권 · 박스 하단 리테스트(진입선 지정가)',
    SETUP_A3_CUP_HANDLE_T2: '셋업 발화 · 컵앤핸들 돌파(장중 진입선 돌파)',
    SETUP_A3_CUP_HANDLE_T2_SHAPED: '셋업 진입권 · 컵앤핸들 돌파(장중 진입선 돌파)',
    SETUP_A3_VCP_T2: '셋업 발화 · VCP 돌파(장중 진입선 돌파)',
    SETUP_A3_VCP_T2_SHAPED: '셋업 진입권 · VCP 돌파(장중 진입선 돌파)',
    SETUP_A3_DOUBLE_BOTTOM_T2: '셋업 발화 · 쌍바닥 돌파(장중 진입선 돌파)',
    SETUP_A3_DOUBLE_BOTTOM_T2_SHAPED: '셋업 진입권 · 쌍바닥 돌파(장중 진입선 돌파)',
    SETUP_A3_FLAT_BASE_T2: '셋업 발화 · 플랫 베이스 돌파(장중 진입선 돌파)',
    SETUP_A3_FLAT_BASE_T2_SHAPED: '셋업 진입권 · 플랫 베이스 돌파(장중 진입선 돌파)',
    SETUP_A4_TIGHT_AFTER_MOVE_T2: '셋업 발화 · 상승 뒤 타이트 조정 돌파(장중 진입선 돌파)',
    SETUP_A4_TIGHT_AFTER_MOVE_T2_SHAPED: '셋업 진입권 · 상승 뒤 타이트 조정 돌파(장중 진입선 돌파)',
    SETUP_A5_HIGH_TIGHT_FLAG_T2: '셋업 발화 · 하이 타이트 플래그(장중 진입선 돌파)',
    SETUP_A5_HIGH_TIGHT_FLAG_T2_SHAPED: '셋업 진입권 · 하이 타이트 플래그(장중 진입선 돌파)',
    SETUP_A5_HIGH_TIGHT_FLAG_T3: '셋업 발화 · 하이 타이트 플래그(종가 확인)',
    SETUP_A5_HIGH_TIGHT_FLAG_T3_SHAPED: '셋업 진입권 · 하이 타이트 플래그(종가 확인)',
    SETUP_A6_DONCHIAN_20_T2: '셋업 발화 · 20일 채널 돌파(장중 진입선 돌파)',
    SETUP_A6_DONCHIAN_20_T2_SHAPED: '셋업 진입권 · 20일 채널 돌파(장중 진입선 돌파)',
    SETUP_A7_DONCHIAN_55_T2: '셋업 발화 · 55일 채널 돌파(장중 진입선 돌파)',
    SETUP_A7_DONCHIAN_55_T2_SHAPED: '셋업 진입권 · 55일 채널 돌파(장중 진입선 돌파)',
    SETUP_A8_STAGE2_WEEKLY_T3: '셋업 발화 · 주봉 2단계 돌파(종가 확인)',
    SETUP_A8_STAGE2_WEEKLY_T3_SHAPED: '셋업 진입권 · 주봉 2단계 돌파(종가 확인)',
    SETUP_A9_CONVERGING_LINES_T2: '셋업 발화 · 수렴형 추세선 돌파(장중 진입선 돌파)',
    SETUP_A9_CONVERGING_LINES_T2_SHAPED: '셋업 진입권 · 수렴형 추세선 돌파(장중 진입선 돌파)',
    SETUP_B1_PIVOT_RETEST_T4: '셋업 발화 · 피벗 리테스트(진입선 지정가)',
    SETUP_B1_PIVOT_RETEST_T4_SHAPED: '셋업 진입권 · 피벗 리테스트(진입선 지정가)',
    SETUP_B2_FLIP_RETEST_T4: '셋업 발화 · 저항→지지 전환 리테스트(진입선 지정가)',
    SETUP_B2_FLIP_RETEST_T4_SHAPED: '셋업 진입권 · 저항→지지 전환 리테스트(진입선 지정가)',
    SETUP_D2_CONFLUENCE_ZONE_T4: '셋업 발화 · 존 중첩 분할(진입선 지정가)',
    SETUP_D2_CONFLUENCE_ZONE_T4_SHAPED: '셋업 진입권 · 존 중첩 분할(진입선 지정가)',
    SETUP_C4_SUPPORT_ZONE_T4: '셋업 발화 · 지지존 분할 매수(진입선 지정가)',
    SETUP_C4_SUPPORT_ZONE_T4_SHAPED: '셋업 진입권 · 지지존 분할 매수(진입선 지정가)',
    SETUP_C1_HOLY_GRAIL_T5: '셋업 발화 · ADX 추세 20일선 눌림(신호봉 고가 매수 스톱)',
    SETUP_C1_HOLY_GRAIL_T5_SHAPED: '셋업 진입권 · ADX 추세 20일선 눌림(신호봉 고가 매수 스톱)',
    SETUP_C2_EMA10_PULLBACK_T4: '셋업 발화 · 10일 지수선 눌림(진입선 지정가)',
    SETUP_C2_EMA10_PULLBACK_T4_SHAPED: '셋업 진입권 · 10일 지수선 눌림(진입선 지정가)',
    SETUP_C2_EMA21_PULLBACK_T4: '셋업 발화 · 21일 지수선 눌림(진입선 지정가)',
    SETUP_C2_EMA21_PULLBACK_T4_SHAPED: '셋업 진입권 · 21일 지수선 눌림(진입선 지정가)',
    SETUP_C3_SMA50_FIRST_TOUCH_T4: '셋업 발화 · 50일선 첫 터치(진입선 지정가)',
    SETUP_C3_SMA50_FIRST_TOUCH_T4_SHAPED: '셋업 진입권 · 50일선 첫 터치(진입선 지정가)',
    SETUP_C5_H2_PULLBACK_T5: '셋업 발화 · 일봉 H2 눌림(신호봉 고가 매수 스톱)',
    SETUP_C6_SURGE_PULLBACK_T4: '셋업 발화 · 급등 뒤 눌림(진입선 지정가)',
    SETUP_C6_SURGE_PULLBACK_T4_SHAPED: '셋업 진입권 · 급등 뒤 눌림(진입선 지정가)',
    SETUP_E1_SPRING_T3: '셋업 발화 · 와이코프 스프링(종가 확인)',
    SETUP_E1_SPRING_T3_SHAPED: '셋업 진입권 · 와이코프 스프링(종가 확인)',
    SETUP_E2_FAILED_BREAKDOWN_T3: '셋업 발화 · 실패한 하향 이탈 회복(종가 확인)',
    SETUP_E2_FAILED_BREAKDOWN_T3_SHAPED: '셋업 진입권 · 실패한 하향 이탈 회복(종가 확인)',
    SETUP_E3_CRR_RECLAIM_T3: '셋업 발화 · 투매 소진 리클레임(종가 확인)',
    SETUP_E3_CRR_RECLAIM_T3_SHAPED: '셋업 진입권 · 투매 소진 리클레임(종가 확인)',
    SETUP_E3_CRR_RECLAIM_T6: '셋업 발화 · 투매 소진 리클레임(종가 진입)',
    SETUP_E3_CRR_RECLAIM_T6_SHAPED: '셋업 진입권 · 투매 소진 리클레임(종가 진입)',
    SETUP_E4_RSI2_OVERSOLD_T6: '셋업 발화 · 상승추세 속 RSI(2) 과매도(종가 진입)',
    SETUP_E4_RSI2_OVERSOLD_T6_SHAPED: '셋업 진입권 · 상승추세 속 RSI(2) 과매도(종가 진입)',
    SETUP_F1_EPISODIC_PIVOT_T1: '셋업 발화 · 에피소딕 피벗(시가·개장 범위)',
    SETUP_F1_EPISODIC_PIVOT_T1_SHAPED: '셋업 진입권 · 에피소딕 피벗(시가·개장 범위)',
    SETUP_F2_POST_GAP_PULLBACK_T4: '셋업 발화 · 갭 뒤 첫 이평 되돌림(진입선 지정가)',
    SETUP_F2_POST_GAP_PULLBACK_T4_SHAPED: '셋업 진입권 · 갭 뒤 첫 이평 되돌림(진입선 지정가)',
    SETUP_F3_GAPDOWN_RECLAIM_T6: '셋업 발화 · 갭다운 리클레임(종가 진입)',
    SETUP_F3_GAPDOWN_RECLAIM_T6_SHAPED: '셋업 진입권 · 갭다운 리클레임(종가 진입)',
    // 러너 후보 태그의 선정 품질 축(stock_strategy::candidate_tags, 가중 0 관측 — 대표님 승인 2026-10-07, STRATEGY §3-2a).
    // 규칙 ⓐ = 52주 고가 근접 + 추세 템플릿 + 현금 품질 백분위 평균 상위 10% · ⓑ = 52주 고가 근접 + 이익수익률 상위 10%.
    SELECT_QUALITY_JUDGED: '선정 품질 판정됨',
    SELECT_QUALITY_TREND_CASH: '선정 품질 ⓐ 추세·현금 상위 10%',
    SELECT_QUALITY_HIGH_VALUE: '선정 품질 ⓑ 고가 근접·이익수익률 상위 10%',
    // 수급 검색 태그의 판정 표지(stock_strategy::candidate_tags, 가중 0 관측 — 대표님 2026-10-07 "측정대상에 넣어").
    SUPPLY_FLOW_JUDGED: '수급 태그 판정됨',
    // 재무 검색 태그의 판정 표지(가중 0 관측 — 대표님 2026-10-08): 재무 우량·실적 서프라이즈 중 하나라도 판정되면 있음.
    FUNDAMENTALS_JUDGED: '재무 태그 판정됨',
  },
  /** §22 운영 명령 이름표(대표님 2026-09-26 "명칭을 명확하게") — 뜻은 러너 실제 동작 그대로(아래 COMMAND_EFFECT). */
  humanCommand: {
    PAUSE_NEW_RISK: '신규 진입 일시정지',
    RESUME_NEW_RISK: '신규 진입 재개',
    KILL_ACTIVATE: '긴급 차단(킬) 켜기',
    KILL_RELEASE: '긴급 차단(킬) 해제',
    REQUEST_RECONCILE: '장부 대사 요청',
    DRAIN: '봇 정상 종료(DRAIN)',
    STOP: '봇 종료(STOP)',
  },
  /** 영수증 `phase` — 컨트롤 손잡이가 따라가는 서버 상태. */
  commandPhase: {
    SENDING: '전송 중',
    RECEIVED: '접수됨',
    DISPATCHED: '러너에 전달됨',
    APPLIED: '완료',
    REJECTED: '거부',
    FAILED: '전달 실패',
    UNKNOWN: '결과 미확정 — 서버 영수증을 받지 못함',
  },
  commandBlock: {
    NOT_RUNNING: '플랫폼 멈춤',
    NOT_ALLOWED: '지금 보낼 수 없음',
  },
  commandIntake: {
    ACCEPTED: '접수(화면의 revision 그대로)',
    ACCEPTED_STALE: '접수(revision 이 바뀌었지만 보호 명령이라 통과 · 기록됨)',
    REJECTED: '접수 거부',
  },
  /** stock-surface `RejectReason` — 원장의 거부 코드. */
  rejectReason: {
    EXPIRED: '유효 시간 지남',
    STALE_COMMAND: '대상이 바뀜(낡은 화면)',
    MISSING_STATE_REFRESH: '최신 상태 확인 없음',
    STATE_REFRESH_REVISION_MISMATCH: '확인한 revision 불일치',
    MISSING_EXPECTED_REVISION: '승인 revision 없음',
    EXPECTED_REVISION_MISMATCH: '승인 revision 불일치',
    MISSING_CONFIRM: '명시 확인 없음',
    MISSING_ACTOR_AUTH: '인증된 사용자 없음',
    ACTOR_MISMATCH: '사용자 불일치',
    MISSING_APPROVAL: '승인 기록 없음',
    FUTURE_EVIDENCE: '미래 시각 증거',
    EVIDENCE_PRECEDES_COMMAND: '명령 이전 증거',
    RUNTIME_REFUSED: '러너가 거부',
  },
  briefPhase: {
    PRE: '장전',
    INTRADAY: '장중',
    CLOSE: '장마감',
  },
  factBasis: {
    LIVE: '장중 실시간',
    SESSION_CLOSE: '이 세션 마감',
    PREV_CLOSE: '전 세션 값',
    OBSERVED: '관측',
    SCHEDULED: '예정',
    RELEASED: '발표됨',
  },
  inputRole: {
    PRIMARY: '이 시장',
    INPUT: '다른 시장 영향(입력)',
  },
  /** §23 지평 점수(`horizon_scoring.py`) — 세 지평은 합산하지 않는다. */
  scoreHorizon: {
    INTRADAY: '단타',
    SWING: '스윙',
    LONG_TERM: '중장기',
  },
  horizonStatus: {
    SCORED: '점수 산출',
    INSUFFICIENT_DATA: '근거 부족',
    BLOCKED: '차단',
    FUTURE_DATA_BLOCKED: '미래 자료 차단',
  },
  /** §23 슬리브(`investment_sleeves.py`) — 투자자 이름은 관점 이름일 뿐 매수 권한이 아니다(관찰 전용). */
  researchSleeve: {
    BUFFETT_CORE: '버핏 관점 — 품질·현금흐름',
    ARK_INNOVATION: 'ARK 관점 — 혁신 성장',
    BURRY_CONTRARIAN: '버리 관점 — 역발상',
  },
  sleeveStatus: {
    RESEARCH_WATCH: '연구 관찰',
    NO_MATCH: '해당 없음',
    INSUFFICIENT_DATA: '근거 부족',
    FUTURE_DATA_BLOCKED: '미래 자료 차단',
  },
  /** 지평 점수·슬리브의 신호·반대 근거·빠진 근거·관문 코드(두 모듈이 내는 코드만). */
  researchCode: {
    analysis_pit_cutoff_after_decision_cutoff: '분석 기준 시각이 판단 시각 뒤',
    ANALYSIS_PIT_AFTER_DECISION_CUTOFF: '분석 기준 시각이 판단 시각 뒤',
    annual_financials: '연간 재무',
    annual_revenue_growth: '연 매출 성장',
    annual_growth_rates: '연간 성장률',
    capital_allocation_history: '자본 배분 이력',
    corporate_action_or_critical_disclosure_risk: '자본거래·중대 공시 위험',
    debt_ratio: '부채비율',
    debt_ratio_lte_100pct: '부채비율 100% 이하',
    drawdown_from_high_lte_minus_25pct: '고점 대비 25% 이상 하락',
    durable_moat_evidence: '지속적 경쟁우위 근거',
    free_cash_flow: '잉여현금흐름',
    full_piotroski_coverage: '피오트로스키 9항목 전부',
    gross_margin: '매출총이익률',
    gross_margin_gte_30pct: '매출총이익률 30% 이상',
    lookback_drawdown: '기간 낙폭',
    per_between_0_and_25: 'PER 0~25',
    per_lte_12_or_pbr_lte_1_5: 'PER 12 이하 또는 PBR 1.5 이하',
    per_or_pbr: 'PER 또는 PBR',
    piotroski_f_score_gte_5: '피오트로스키 5점 이상',
    piotroski_f_score_gte_7_of_9: '피오트로스키 9점 중 7점 이상',
    piotroski_survival_check: '피오트로스키 생존 점검',
    positive_earnings_multiple: '이익 배수 양수',
    positive_free_cash_flow: '잉여현금흐름 흑자',
    price_above_sma60: '가격이 60일선 위',
    product_adoption: '제품 채택 근거',
    rd_intensity: '연구개발 비중',
    return_on_assets: '총자산이익률',
    revenue_growth_gte_20pct: '매출 성장 20% 이상',
    roa_gte_5pct: 'ROA 5% 이상',
    sma60_price_confirmation: '60일선 가격 확인',
    tam_and_unit_economics: '시장 규모·단위 경제성',
    technicals: '기술지표',
    technicals_and_fresh_price: '기술지표·신선한 시세',
    fresh_session_aware_price: '세션 반영 신선한 시세',
    investor_flow_or_sector_relative_strength: '투자자 수급 또는 섹터 상대강도',
    filing_risk_assessment: '확인된 공시 위험 판단',
    investor_flow: '분석 기준 일별 투자자 수급',
    five_complete_foreign_and_institution_observations: '외국인·기관 합계가 모두 있는 최근 5행',
    trading_session_coverage_not_verified: '최근 5거래일 누락 여부 미확인',
    sector_relative_strength: '섹터 상대강도',
    intraday_trade_value_or_volume: '장중 거래대금·거래량',
    trade_value_for_comparable_liquidity: '비교 가능한 거래대금',
    at_least_two_moving_averages: '이동평균 2개 이상',
    sma5_sma20_or_rsi14: '5·20일선 또는 RSI14',
    rsi_volatility_or_252d_range: 'RSI·변동성 또는 52주 범위',
    business_or_filing_evidence: '사업·공시 근거',
    candidate_catalyst_or_filing_evidence: '후보 촉매·공시 근거',
    debt_current_ratio_or_net_debt: '부채·유동비율 또는 순부채',
    piotroski_coverage_below_6_of_9: '피오트로스키 관측 6항목 미만',
    piotroski_fcf_roa_or_cash_conversion: '피오트로스키 현금흐름·ROA·현금전환',
    piotroski_unobserved_components: '피오트로스키 관측 안 된 항목',
    positive_per_or_pbr: 'PER·PBR 양수',
    FRESH_SESSION_PRICE_REQUIRED: '세션 신선 시세 필요',
    INTRADAY_LIQUIDITY_EVIDENCE_REQUIRED: '장중 유동성 근거 필요',
    INTRADAY_TIMING_EVIDENCE_REQUIRED: '장중 타이밍 근거 필요',
    CANDIDATE_LIQUIDITY_OR_SPREAD_RISK: '유동성·호가 스프레드 위험',
    EXTREME_ATR_RELATIVE_TO_PRICE: '가격 대비 변동폭 과다',
    THIN_FLOAT_GAP_RISK: '유통 주식 적음 — 갭 위험',
    CRITICAL_EXTRACTIVE_FILING_FINDING: '공시 원문에서 중대 사항',
    GRADE_A_REQUIRES_BROADER_INDEPENDENT_EVIDENCE: 'A 등급은 더 넓은 독립 근거 필요',
    RECENT_DILUTION_REQUIRES_CAPITAL_RAISE_REVIEW: '최근 희석 — 자금조달 검토 필요',
    RECENT_MATERIAL_DILUTION_OR_REFIX: '최근 중대 희석·리픽싱',
    VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_4PCT: '확인된 시간외 4% 이상 하락',
    VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT: '확인된 시간외 8% 이상 하락',
  },
  /** 캘린더 결정론 해석 규칙 판(생산자 `policy_version`). */
  policyVersion: {
    'macro-interpretation.v1': '매크로 해석 규칙 1판',
  },
  /** 캘린더 실적 행의 생산자 키(국장 `kr_earnings` · 미장 실적 일정). */
  earningsKey: {
    basis: '날짜 근거',
    estimated: '추정 날짜',
    n_samples: '추정 표본(과거 공시 수)',
    deadline: '법정 제출 기한',
    hour: '발표 시점',
    quarter: '분기',
    year: '회계연도',
    eps_estimate: 'EPS 예상',
    revenue_estimate: '매출 예상',
    eps_prior_year_actual: '전년 같은 분기 EPS',
    eps_prior_year_period: '전년 비교 분기',
    eps_yoy_status: '전년 대비',
    eps_yoy_delta: 'EPS 전년 대비 차',
    eps_yoy_pct: 'EPS 전년 대비 %',
    eps_yoy_reason: '전년 대비 산출 불가 사유',
  },
  earningsBasis: {
    pattern: '과거 공시 패턴으로 추정',
    statutory: '법정 제출 기한',
  },
  earningsHour: {
    bmo: '장 시작 전',
    amc: '장 마감 뒤',
  },
  /** 발표 뒤 반응 축(생산자 키). */
  reactionAxis: {
    BTC: '비트코인',
    DXY: '달러지수',
    NQ: '나스닥100 선물',
    US2Y: '미 2년물 금리 방향',
    ES: 'S&P 500 선물',
    USDKRW: '원/달러',
  },
  /** 러너 기준가의 원천(`runtime_mark.source`). */
  markSource: {
    BOOK_MID: '호가 중간값',
    TRADE: '최근 체결(S1)',
    D1_CLOSE: '직전 일봉 종가',
  },
  /** 닫힌 로트 집계의 코호트(슬리브별 · 전체). */
  cohort: {
    SWING: '스윙',
    ACCUMULATE: '적립',
    UNKNOWN: '슬리브 기록 없는 로트',
    ALL: '전체',
  },
  /** STRATEGY §11 측정 라벨 — 판정이 아니라 표본 크기 표시. */
  evidenceLabel: {
    HOLD: '표본 부족(30건 미만)',
    REVIEW: '검토 가능(30건 이상)',
  },
  gemVerdict: {
    MET: '충족',
    NOT_MET: '미충족',
    UNKNOWN: '판정 불가',
  },
  curveBasis: {
    MARKET_SAMPLE: '일별 표본(시장별 평가액)',
    CASH_ONLY: '예수금(그 날 이 시장 보유 없음)',
    NOT_RECORDED: '그 날 보유 평가액 기록 없음',
    LIVE_SNAPSHOT: '지금 토스 스냅샷',
    CAPITAL_SAMPLE: '자본 표본(원화 환산)',
  },
  regime: {
    bull: '강세',
    bear: '약세',
    sideways: '횡보',
    calm: '안정',
    normal: '보통',
    elevated: '높음',
    panic: '공포',
    up: '상승',
    down: '하락',
    flat: '보합',
    correction_in_uptrend: '상승 추세 중 조정',
    uptrend_run: '상승 추세 순항',
    uptrend_pause: '상승 추세 숨고르기',
    downtrend: '하락 추세',
    bear_rally: '하락 추세 중 반등',
    basing_watch: '바닥 탐색',
    range_break_down_watch: '박스권 하단 이탈 주의',
    range_break_up_watch: '박스권 상단 돌파 주시',
    range: '박스권',
    broad_strength: '폭넓은 강세',
    narrow_strength: '좁은 강세(지수↑ · 종목↓)',
    broad_weakness: '폭넓은 약세',
    washout_rebound: '투매 뒤 반등',
    neutral: '중립',
  },
  changeReason: {
    stale: '갱신 없음',
    'scenario queue is tracking this scenario (WATCHING)': '대기열이 추적 시작(관찰)',
    'scenario queue is tracking this scenario (READY)': '대기열이 추적 시작(진입 준비)',
    'scenario is no longer tracked by the queue': '대기열 추적 끝',
    'pinned scenario valid_until elapsed': '고정 시나리오 유효 기한 지남',
    'scenario queue reached TRIGGERED': '대기열 — 트리거 도달',
    'scenario queue reached SUBMITTED_LEG1': '대기열 — 1차 주문 제출',
    'position created from exact originating scenario revision': '이 시나리오 개정으로 포지션 생성',
    'originating scenario passed entry gate before position creation': '포지션 생성 전 진입 관문 통과',
    price_stop: '가격 손절선 도달',
    price_below_scenario_stop: '시나리오 손절선 아래',
    loose_fill: '느슨한 체결',
    force_at_edge: '경계 강제',
    c1c_retest: '돌파 뒤 재시험(일봉)',
    c1c_retest_minute: '돌파 뒤 재시험(분봉)',
    invalidation: '무효 조건 충족',
    maturation: '신호 성숙',
    screener: '스크리너',
    deep_entry: '깊은 진입',
    scenario_unfilled: '시나리오 미체결',
  },
  dataSource: {
    krx_openapi: 'KRX Open API',
    kis_index_daily: 'KIS 지수 일봉',
    kis_overseas_dailyprice: 'KIS 해외 일봉',
    kis_daily: 'KIS 일봉',
    yahoo: '야후 파이낸스',
  },
  exportSection: {
    instrument_workspaces: '종목 작업공간',
    linked_ideas: '연계 아이디어',
    market_briefs: '세션 리포트',
    market_sentiment: '시장 심리',
    open_gap_forecast: '시가 갭 예보',
    sector_flow: '섹터 흐름',
    analysis_jobs: '분석 작업',
    auto: '자동매매',
    benchmark_race: '벤치마크 비교',
    briefing_session: '세션 브리핑',
    candidates: '후보',
    chart_series: '차트 시계열',
    command_receipts: '명령 영수증',
    company_analysis: '기업 분석',
    customs_trade: '수출입 통계',
    experiments: '실험',
    explanations: '설명',
    external_context_features: '외부 컨텍스트 신호',
    external_position_consensus: '외부 포지션 합의',
    intake_funnel: '유입 깔때기',
    interpretation: '해석',
    kr_earnings: '국장 실적 일정',
    kr_index_live: '국장 지수 실시간',
    kr_macro_calendar: '국장 경제 일정',
    kr_market_news: '국장 시장 뉴스',
    kr_night_live: '국장 야간 실시간',
    macro_kr: '국장 거시',
    macro_release_analysis: '거시 발표 분석',
    market_flow_analysis: '시장 수급 분석',
    market_flows: '시장 수급',
    performance: '성과',
    positions: '포지션',
    public_figure_posts: '인물 발언',
    scenario_evaluation_jobs: '시나리오 평가 작업',
    scenarios: '시나리오',
    sector_rs: '섹터 상대강도',
    signal_scorecard: '신호 성적표',
    source_health: '원천 건강',
    stock_ownership_radar: '지분 변동',
    system: '시스템',
    tokenized_markets: '토큰화 시장',
    trading_scenario_views: '매매 시나리오 보기',
    us_market: '미장 시장',
    watchlist: '관심종목',
    watchlist_disclosures: '관심종목 공시',
    watchlist_news: '관심종목 뉴스',
  },
  /** 스캔 엔진 신호(engine_votes — stockbot/entry/watch/engine_lens.py 이름표 그대로). */
  engineVote: {
    VCP_DETECTED: 'VCP 변동성 수축',
    VCP_NEAR_PIVOT: 'VCP 피벗 임박',
    POCKET_PIVOT_DETECTED: '포켓 피벗',
    OVERSOLD_REVERSAL_DETECTED: '과매도 반전',
    GAPDOWN_RECLAIM_DETECTED: '갭다운 리클레임',
    GAP_UP_CONTINUATION_DETECTED: '갭업 연속',
    MOMENTUM_52W_BREAKOUT_DETECTED: '52주 신고가 모멘텀',
    BB_SQUEEZE_BREAKOUT_DETECTED: '볼린저 스퀴즈',
    TTM_SQUEEZE_FIRE_DETECTED: 'TTM 스퀴즈 발화',
    VOLUME_MONEY_SURGE_DETECTED: '거래대금 폭증',
    VOLUME_DRYUP_PULLBACK_DETECTED: '거래량 마름 눌림',
    PULLBACK_52W_DETECTED: '52주 고가 눌림',
    TAIL_REVERSION_DETECTED: '꼬리 반전',
    REVERSAL_CANDLE_CONFIRMED: '반전 캔들 확정',
    CONNORS_RSI_OVERSOLD: 'Connors RSI2 과매도',
    CONNORS_RSI_STRONG_OVERSOLD: 'Connors RSI2 강한 과매도',
    ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT: 'Anchored VWAP 고점앵커 지지',
    ANCHORED_VWAP_LOW_ANCHOR_REVERSAL: 'Anchored VWAP 저점앵커 반전',
    ANCHORED_VWAP_RECLAIM: 'Anchored VWAP 리클레임',
    ANCHORED_VWAP_ABOVE_BOTH: 'Anchored VWAP 양 위',
    MTF_ALIGNED: '다중시간프레임 정렬',
    INTRADAY_ORB_BREAKOUT: 'ORB 돌파(장중)',
    INTRADAY_VWAP_RECLAIM: 'VWAP 리클레임(장중)',
    INTRADAY_ABOVE_VWAP: 'VWAP 위(장중)',
    FUND_QUALITY_STRONG: '펀더멘털 우량(Piotroski)',
    SUE_EARNINGS_PREMIUM: '실적 서프라이즈(SUE)',
    RS_LEADER: '상대강도 리더',
    SECTOR_LEADING: '섹터 주도',
    RESIDUAL_MOMENTUM_LEADER: '잔차 모멘텀 리더',
    DYNAMIC_MOMENTUM_LEADER: '동적 모멘텀 리더',
    COUNTER_TREND_LEADER: '역행 강도 리더',
    OBI_BID_HEAVY: '호가 매수우위(OBI)',
    FOREIGN_BROKER_NET_BUY: '외국계 순매수',
    FOREIGN_MEMBER_ACCUMULATION: '외국인 회원사 매집',
    SUPPLY_FOREIGN_INST_STREAK: '외인·기관 쌍끌이',
    SUPPLY_ACCELERATING: '수급 가속',
    SHORT_COVER_CANDIDATE: '숏커버 후보',
    NEWS_VELOCITY_SURGE: '뉴스 관심 급증',
    DISCLOSURE_BLOCK_RISK: '공시 차단 위험',
    DISCLOSURE_WARN_RISK: '공시 경고',
    SHORT_SURGE_RISK: '공매도 급증',
    SHORT_SURGE_PROXY: '공매도 급증 추정(대차·공매도 체결)',
    FOREIGN_MEMBER_DISTRIBUTION: '외국인 분산매도',
    FUND_QUALITY_WEAK: '펀더 약함',
    SUE_EARNINGS_DRIFT_DOWN: '실적 하향 드리프트',
    CREDIT_BALANCE_DROP: '신용잔고 급감',
    OBI_ASK_HEAVY: '호가 매도우위(OBI)',
    RS_LAGGARD: '상대강도 약세',
    SECTOR_LAGGING: '섹터 약세',
    RESIDUAL_MOMENTUM_LAGGARD: '잔차 모멘텀 약세',
    DYNAMIC_MOMENTUM_LAGGARD: '동적 모멘텀 약세',
    COUNTER_TREND_LAGGARD: '역행 강도 열위',
    CONNORS_RSI_OVERBOUGHT: 'Connors RSI2 과매수',
    CONNORS_RSI_STRONG_OVERBOUGHT: 'Connors RSI2 강한 과매수',
    ANCHORED_VWAP_BELOW_BOTH: 'Anchored VWAP 양 아래',
  },
  /** 지표 판정 블록의 지표 코드(생산자 `stockbot/analysis/metric_evaluations.py`). */
  metric: {
    per: 'PER',
    pbr: 'PBR',
    roa_pct: 'ROA',
    operating_margin_pct: '영업이익률',
    gross_margin_pct: '매출총이익률',
    revenue_yoy_pct: '매출 증가율',
    debt_ratio_pct: '부채비율',
    current_ratio_pct: '유동비율',
    interest_coverage: '이자보상배율',
    piotroski_f_score: '피오트로스키 점수',
    drawdown_from_close_pct: '3년 고점 대비 하락',
    market_cap: '시가총액',
    realized_vol_annual_pct: '연 변동성',
  },
  /** 비교군 안 값의 크기 위치(좋고 나쁨 아님). */
  metricPosition: {
    HIGH: '높음',
    MIDDLE: '중간',
    LOW: '낮음',
  },
  /** 지표 방향 규칙을 옮긴 판정. */
  metricVerdict: {
    FAVORABLE: '유리',
    NEUTRAL: '중립',
    UNFAVORABLE: '불리',
  },
  /** 피오트로스키 9항목(생산자 `piotroski.components`). */
  piotroskiItem: {
    ni_positive: '순이익 흑자',
    cfo_positive: '영업현금흐름 흑자',
    roa_increase: 'ROA 개선',
    cfo_gt_ni: '영업현금흐름 > 순이익',
    leverage_decrease: '장기부채 비율 감소',
    current_ratio_increase: '유동비율 개선',
    no_new_issuance: '신주 발행 없음',
    gross_margin_increase: '매출총이익률 개선',
    asset_turnover_increase: '자산회전율 개선',
  },
  /** 컨센서스 추천 분포 칸(미장 `recommendations`) · 국장 증권사 의견 코드. */
  recommendation: {
    strong_buy: '적극 매수',
    buy: '매수',
    hold: '보유',
    sell: '매도',
    strong_sell: '적극 매도',
    BUY: '매수',
    HOLD: '보유',
    SELL: '매도',
    STRONG_BUY: '적극 매수',
    STRONG_SELL: '적극 매도',
    MAINTAINED: '유지',
    UPGRADED: '상향',
    DOWNGRADED: '하향',
    NEW: '신규',
  },
  /** 미국 리서치 구성의 원천 건강(생산자 `us_research.components[].health`). */
  researchHealth: {
    LIVE: '최신',
    STALE: '지연',
    UNSUPPORTED: '원천 없음',
    MISSING: '없음',
    PARTIAL: '일부',
  },
  // ── §17.1 시장 후보 정보 카드 ──
  scoreAxis: {
    base_structure: '베이스 구조',
    level_strength: '레벨 강도',
    level_distance: '레벨까지 거리',
    rvol: '상대 거래량',
    trend_template: '추세 템플릿',
    trend: '추세',
    leadership: '주도성',
    overhead_room: '위 매물 여유',
    sector_rs: '섹터 상대강도',
    money_surge: '거래대금 급증',
    catalyst_freshness: '재료 신선도',
    news_velocity: '뉴스 속도',
    pullback_depth: '눌림 깊이',
    reversal_confirm: '반등 확인',
    spring_shape: '스프링 모양',
    support_state: '지지 상태',
    volume_dryup: '거래량 감소',
  },
  scoreState: {
    scored: '채점',
    absent_data: '데이터 없음',
  },
  /** 점수 3축의 뜻 — 생산자 candidate_ranker `_apply_profile_scores` 의 정의를 옮긴 설명(값이 아니라 말). */
  scoreMeaning: {
    context: '종합 — 스카우트 타이밍 순위와 장중·스윙 품질 순위의 평균(횡단면 백분위 0–100, 정렬 보조축)',
    swing: '스윙 맥락 — 추세·레벨·수급 등 스윙 요인 묶음의 합성(0–100), 요인이 모자라면 스카우트 점수로 대체',
    intraday: '장중 잠재력 — 당일형 요인의 횡단면 정규화 결합(0–100), 요인이 모자라면 스카우트 점수로 대체',
  },
  /** 등급 근거 축의 적중 규칙 — 생산자 candidate_grade.py 의 상수를 옮긴 설명(A ≥ 3축 · B ≥ 2축, 가중 0). */
  gradeAxisRule: {
    SCREENER_HIT: '이름 붙은 검색식 1개 이상 통과',
    CANDIDATE_TYPES: '후보 유형 3개 이상 겹침',
    SUPPORT_CONFLUENCE: '지지 합류 구간 2개 이상',
    LEADERSHIP: '상대강도·역행 강도 주도주 태그',
    PLAYBOOK_SCORE: '플레이북 점수 50 이상',
  },
  signal: {
    ANCHORED_VWAP_ABOVE_BOTH: '두 기준 VWAP 위',
    ANCHORED_VWAP_BELOW_BOTH: '두 기준 VWAP 아래',
    ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT: '고점 기준 VWAP 지지',
    ANCHORED_VWAP_LOW_ANCHOR_REVERSAL: '저점 기준 VWAP 반등',
    ANCHORED_VWAP_RECLAIM: 'VWAP 회복',
    ASC_TRIANGLE_NEAR_BREAKOUT: '상승 삼각형 돌파 임박',
    BB_SQUEEZE_BREAKOUT_DETECTED: '볼린저 수축 돌파',
    BEAR_ACCUMULATE_NEAR: '약세장 매집 근접',
    BULL_FLAG_DETECTED: '상승 깃발',
    BULL_FLAG_NEAR_BREAKOUT: '상승 깃발 돌파 임박',
    BULL_PENNANT_DETECTED: '상승 페넌트',
    BULL_PENNANT_NEAR_BREAKOUT: '상승 페넌트 돌파 임박',
    CAPITULATION_VOLUME: '투매 거래량',
    CATALYST_OTHER: '기타 재료',
    CATALYST_POLITICAL: '정책 재료',
    CLOSE_NEUTRAL: '종가 중립',
    CLOSE_STRONG: '종가 강함',
    CLOSE_WEAK: '종가 약함',
    CONNORS_RSI_OVERBOUGHT: '코너스 RSI 과매수',
    CONNORS_RSI_OVERSOLD: '코너스 RSI 과매도',
    CONNORS_RSI_STRONG_OVERBOUGHT: '코너스 RSI 강한 과매수',
    CONNORS_RSI_STRONG_OVERSOLD: '코너스 RSI 강한 과매도',
    COUNTER_TREND_LEADER: '역행 강세',
    CREDIT_BALANCE_DROP: '신용잔고 감소',
    CUP_HANDLE_DETECTED: '컵앤핸들',
    CUP_HANDLE_NEAR_PIVOT: '컵앤핸들 피벗 근접',
    DISCLOSURE_BLOCK_RISK: '공시 차단 위험',
    DISCLOSURE_BUYBACK: '자사주 매입 공시',
    DISCLOSURE_CONTRACT: '수주·계약 공시',
    DISCLOSURE_WARN_RISK: '공시 주의 위험',
    DOUBLE_BOTTOM_DETECTED: '쌍바닥',
    DOUBLE_BOTTOM_NEAR_BREAKOUT: '쌍바닥 돌파 임박',
    DOUBLE_TOP_DETECTED: '쌍봉',
    FALLING_WEDGE_DETECTED: '하락 쐐기',
    FALLING_WEDGE_NEAR_BREAKOUT: '하락 쐐기 돌파 임박',
    FIB_LEVEL_PRESENT: '피보나치 레벨 있음',
    FUND_QUALITY_STRONG: '재무 품질 강함',
    FUND_QUALITY_WEAK: '재무 품질 약함',
    GOVERNANCE_CONVERTIBLE_ISSUE: '전환사채 발행',
    GOVERNANCE_EQUITY_ISSUE: '유상증자',
    GOVERNANCE_INSIDER_FILING: '내부자 신고',
    GOVERNANCE_MAJOR_HOLDER_CHANGE: '최대주주 변동',
    GOVERNANCE_TREASURY_DISPOSAL: '자사주 처분',
    HS_TOP_DETECTED: '헤드앤숄더 천장',
    INVERSE_HS_DETECTED: '역헤드앤숄더',
    INVERSE_HS_NEAR_BREAKOUT: '역헤드앤숄더 돌파 임박',
    ISLAND_BOTTOM_NEAR_BREAKOUT: '아일랜드 바닥 돌파 임박',
    KOSPI_REGIME_SOFT_WEIGHT: '코스피 국면 약가중',
    LEVEL_CONFLUENCE_2: '지지 레벨 2중 합류',
    LEVEL_CONFLUENCE_3: '지지 레벨 3중 합류',
    LEVEL_CONFLUENCE_4: '지지 레벨 4중 합류',
    LIMIT_UP_FAR: '상한가까지 멂',
    LIMIT_UP_MID: '상한가까지 중간',
    LIMIT_UP_NEAR: '상한가 근접',
    LIQUIDITY_ASSESSED: '유동성 평가됨',
    MA_LEVEL_PRESENT: '이평선 레벨 있음',
    MOMENTUM_52W_BREAKOUT_DETECTED: '52주 신고가 돌파',
    MPL_SURGE_DAY: '급등일',
    MPL_T1_DETECTED: '급등 뒤 1차 눌림',
    MPL_T2_DETECTED: '급등 뒤 2차 눌림',
    MTF_ALIGNED: '다중 시간대 정렬',
    NO_REVERSAL_CANDLE: '반전 캔들 없음',
    OVERHEAD_SUPPLY_CLEAR: '위 매물 없음',
    OVERHEAD_SUPPLY_HEAVY: '위 매물 많음',
    OVERHEAD_SUPPLY_LIGHT: '위 매물 적음',
    OVERSOLD_CONNORS: '코너스 과매도',
    OVERSOLD_REVERSAL_DETECTED: '과매도 반등',
    POCKET_PIVOT_DETECTED: '포켓 피벗',
    PRICE_CHANNEL_DOWN: '하락 채널',
    PRICE_CHANNEL_FLAT: '횡보 채널',
    PRICE_CHANNEL_UP: '상승 채널',
    PULLBACK_52W_DETECTED: '52주 고점 뒤 눌림',
    QS_PULLBACK: '품질주 눌림',
    QUALITY_DIP_ONLY: '품질주 하락만',
    RANGE_EXPANSION: '변동폭 확대',
    RECTANGLE_DETECTED: '박스권',
    RECTANGLE_NEAR_BREAKOUT: '박스 돌파 임박',
    RESIDUAL_MOMENTUM_LEADER: '잔차 모멘텀 주도',
    RESISTANCE_CONFLUENCE_2: '저항 2중 합류',
    RESISTANCE_CONFLUENCE_3: '저항 3중 합류',
    RESISTANCE_CONFLUENCE_4: '저항 4중 합류',
    RESISTANCE_CONFLUENCE_5: '저항 5중 합류',
    REVERSAL_CANDLE_CONFIRMED: '반전 캔들 확인',
    REVERSAL_ONLY: '반전만',
    ROUNDING_BOTTOM_DETECTED: '원형 바닥',
    ROUNDING_BOTTOM_NEAR_BREAKOUT: '원형 바닥 돌파 임박',
    SCREENER_EARNINGS_SURPRISE_DRIFT: '실적 서프라이즈 추세',
    SCREENER_LIMIT_UP_IMMINENT: '상한가 임박',
    SCREENER_THEME_LEADER: '테마 주도주',
    SECTOR_LAGGING: '섹터 부진',
    SECTOR_LEADING: '섹터 선도',
    SHORT_SALE_RATIO_HIGH: '공매도 비중 높음',
    SHORT_SALE_RATIO_LOW: '공매도 비중 낮음',
    STOCK_TREND_DOWNTREND: '하락 추세',
    STOCK_TREND_SIDEWAYS: '횡보 추세',
    STOCK_TREND_UPTREND: '상승 추세',
    SUE_EARNINGS_DRIFT_DOWN: '실적 하향 추세',
    SUE_EARNINGS_PREMIUM: '실적 서프라이즈 프리미엄',
    SUPPLY_FOREIGN_ONLY_STREAK: '외국인 단독 연속 순매수',
    SUPPLY_INST_ONLY_STREAK: '기관 단독 연속 순매수',
    SUPPLY_STRENGTH_BOTTOM: '수급 강도 하위',
    SUPPLY_STRENGTH_TOP: '수급 강도 상위',
    SUPPORT_ZONE_HOLD: '지지 구간 유지',
    SUPPORT_ZONE_RECLAIM: '지지 구간 회복',
    SYM_TRIANGLE_BREAKOUT_UP: '대칭 삼각형 상향 돌파',
    SYM_TRIANGLE_DETECTED: '대칭 삼각형',
    TAIL_REVERSION_DETECTED: '꼬리 되돌림',
    THEME_CLUSTER_MEMBER: '테마 묶음 소속',
    THEME_LEADER_CANDIDATE: '테마 주도 후보',
    TRENDLINE_LEVEL_ABSENT: '추세선 레벨 없음',
    TRENDLINE_LEVEL_PRESENT: '추세선 레벨 있음',
    TREND_TEMPLATE_FAIL: '추세 템플릿 미달',
    TREND_TEMPLATE_NEAR: '추세 템플릿 근접',
    TREND_TEMPLATE_PASS: '추세 템플릿 통과',
    TRIPLE_BOTTOM_DETECTED: '삼중 바닥',
    TRIPLE_BOTTOM_NEAR_BREAKOUT: '삼중 바닥 돌파 임박',
    TTM_SQUEEZE_FIRE_DETECTED: 'TTM 스퀴즈 발화',
    VALUE_PULLBACK_COHORT: '가치 눌림 묶음',
    VOLUME_DRYUP_PULLBACK_DETECTED: '거래량 감소 눌림',
    VOLUME_MONEY_SURGE_DETECTED: '거래대금 급증',
    WATCHLIST_SEED: '관심종목에서 편입',
    WEEKLY_LEVEL_PRESENT: '주봉 레벨 있음',
    WYCKOFF_SPRING_DETECTED: '와이코프 스프링',
  },
  usEngine: {
    US_52W_HIGH_PROX: '52주 고가 근접도',
    US_COMPLETED_RETURN: '완료봉 수익률',
    US_COMPLETED_RVOL_20: '완료봉 상대 거래량(20일)',
    US_LOW_VOL_126: '저변동성(126일)',
    US_MOMENTUM_12_1: '12-1 모멘텀',
    US_RESIDUAL_MOMENTUM: '잔차 모멘텀',
    US_SECTOR_RS: '섹터 상대강도',
  },
  engineFamily: {
    eod_continuation: '마감 뒤 지속',
    event: '이벤트',
    level: '레벨',
    liquidity: '유동성',
    playbook: '플레이북',
    regime: '시장 국면',
    residual_momentum: '잔차 모멘텀',
    risk: '위험',
    sector_rs: '섹터 상대강도',
    trend: '추세',
    volume: '거래량',
  },
  thesisType: {
    breakout_momentum_long: '돌파 모멘텀 매수',
    oversold_reversion_long: '과매도 되돌림 매수',
    pullback_to_support_long: '지지 눌림 매수',
    sector_strength_long: '섹터 강세 매수',
  },
  expectedPath: {
    breakout_extension: '돌파 뒤 연장',
    oversold_snapback: '과매도 반등',
    pullback_to_support_rebound: '지지 눌림 뒤 반등',
  },
  predicate: {
    level_respect: '레벨 지킴',
    rvol_confirm: '상대 거래량 확인',
    spread_ok: '호가 스프레드 정상',
    trigger_level_break_intraday: '장중 트리거 레벨 이탈',
    structure_break_intraday: '장중 구조 이탈',
    rvol_collapse: '상대 거래량 붕괴',
    sector_rs_break: '섹터 상대강도 이탈',
    vwap_loss_intraday: '장중 VWAP 이탈',
    scenario_not_expired: '시나리오 유효기간 안',
    evidence_keys_present: '선언한 근거 입력 존재',
    pit_cutoff_not_future: '가설 기준시점이 미래가 아님',
  },
  matchBasis: {
    breakout_level: '돌파 레벨',
    pullback_zone: '눌림 지지 구간',
  },
  floorSource: {
    base_low: '베이스 저점(지지 구간 하단)',
    base_low_absent: '지지 구간 없음 — 돌파 레벨',
    base_low_too_deep: '지지 구간이 너무 깊음 — 돌파 레벨',
    pullback_zone_lo: '눌림 지지 구간 하단',
    declared_deeper_than_zone: '선언 레벨이 구간보다 깊음',
    declared_too_deep: '선언 레벨이 너무 깊음',
  },
  scenarioVerdict: {
    SCENARIO_BUILT: '시나리오 성립',
    // G-01(eeb14c02) — 러너가 만든 시나리오를 그대로 투영, 셋업 패키지는 화면이 다시 계산하지 않음. 사유는 서버 reason 을 뒤에 붙인다.
    RUNNER_SCENARIO: '러너가 만든 시나리오',
    SCENARIO_NOT_RECOMPUTED: '셋업 패키지는 화면에서 다시 계산하지 않음 — 러너 기록을 봄',
    RUNNER_NOT_READY: '러너 기록을 읽지 못함',
    NOT_TRACKED: '이 종목은 러너가 추적하지 않음',
    RUNNER_OBSERVING: '발굴됨 · 시나리오 대기',
    RUNNER_CLOSED: '닫힘',
    NO_RUNNER_CANDIDATE: '러너 후보 없음',
    NO_LIVE_DETECTION: '최근 돌파 검출 없음',
    STALE_BREAKOUT: '돌파가 이미 진행됨',
    ENTRY_UNREACHABLE: '트리거가 도달 범위 밖',
    HORIZON_EXPIRED: '유효기간 지남',
    INSUFFICIENT_HISTORY: '일봉 이력 부족',
    ATR_UNAVAILABLE: 'ATR 없음',
    NO_BARS: '일봉 없음',
    PACKAGE_UNAVAILABLE: '러너 패키지를 읽지 못함',
    NO_SCENARIO_PACKAGE: '시나리오 규칙 패키지 없음',
    HISTORY_UNREADABLE: '일봉 이력을 읽지 못함',
    KERNEL_REFUSED: '계산 커널 거부',
    CALENDAR_UNKNOWN: '거래일 달력 판정 불가 — 달력이 그 날을 싣지 않음',
    DEGENERATE_STOP: '손절가 성립 안 함',
    DEGENERATE_ENTRY: '진입가 성립 안 함',
    NOT_POSITIVE: '가격이 양수가 아님',
    SUPPORT_ZONE_INCONSISTENT: '지지 구간 판정 불일치',
    NO_INVALIDATION_STRUCTURE: '무효화선으로 쓸 베이스 존 없음',
    NO_HARD_STOP_CUSHION: '패키지에 하드 손절 쿠션 없음',
  },
  scenarioState: {
    BELOW_TRIGGER: '트리거 아래 — 돌파 대기',
    AT_OR_ABOVE_TRIGGER: '트리거 위 — 되돌림·확인 대기',
    EXPIRED: '유효기간 지남',
  },
  detector: {
    MOMENTUM_52W: '52주 신고가 돌파',
    RECTANGLE: '박스 돌파',
  },
  detectorReason: {
    below_52w_proximity: '52주 고가의 99% 미만',
    not_bullish_close: '양봉 아님',
    base_too_wide: '직전 30일 변동 6% 이상(베이스 넓음)',
    volume_insufficient: '거래량이 20일 평균의 2배 미만',
    close_below_trend: '종가가 추세 이평 아래',
    too_few_top_touches: '상단 터치 부족',
    too_few_bottom_touches: '하단 터치 부족',
    box_too_narrow: '박스 폭 너무 좁음',
    box_too_wide: '박스 폭 너무 넓음',
    touches_not_alternating: '상·하단 터치가 번갈지 않음',
    no_breakout: '상단 확인선(+0.5%) 미돌파',
  },
  rectState: {
    broke_out: '상단 돌파',
    above_box: '상단 위(미확인)',
    near_top: '상단 근접',
    in_box: '박스 안',
    below_box: '박스 아래',
  },
  levelSource: {
    weekly_support: '주봉 지지',
    weekly_resistance: '주봉 저항',
    support: '셋업 지지',
    resistance: '셋업 저항(돌파 레벨)',
    support_zone_lo: '지지 구간 하단',
    support_zone_hi: '지지 구간 상단',
    resistance_zone_lo: '저항 구간 하단',
    resistance_zone_hi: '저항 구간 상단',
    vp_poc: '매물대 중심',
    vp_vah: '매물대 상단',
    vp_val: '매물대 하단',
    supply_zone_lo: '매물 구간 하단',
    supply_zone_hi: '매물 구간 상단',
    prior_high: '전일 고가',
    prior_low: '전일 저가',
    prior_close: '전일 종가',
    ma_support: '이평 지지',
    ma_resistance: '이평 저항',
    fib_support: '피보나치 지지',
    fib_resistance: '피보나치 저항',
    trendline_support: '추세선 지지',
    trendline_resistance: '추세선 저항',
    pattern_target: '패턴 목표',
    limit_up_price: '상한가',
    intraday_swing_low: '장중 스윙 저점',
    vwap: 'VWAP',
    orb_high: '시초 범위 상단',
    orb_low: '시초 범위 하단',
    premarket_high: '프리마켓 고가',
    premarket_low: '프리마켓 저가',
  },
  keyLevel: {
    price: '기준 종가',
    resistance: '돌파 레벨(검출)',
    support: '베이스 하단(검출)',
    prior_high: '전일 고가',
    prior_low: '전일 저가',
    prior_close: '전일 종가',
    weekly_resistance: '주봉 저항',
    weekly_support: '주봉 지지',
    ma_resistance: '이평 저항',
    ma_support: '이평 지지',
    trendline_resistance: '추세선 저항',
    trendline_support: '추세선 지지',
  },
  /** S04 진입 규칙식 — 패키지 원문(strategy.toml [entry])을 말로. 식이 바뀌면 원문 그대로 보인다(번역 없음). */
  guardExpr: {
    "level_respect AND (rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')": '무장 — 트리거 레벨을 지키고 장중 상대 거래량이 확인·완충 구간',
    'resistance_break AND tick_rvol >= 2.0 AND session_turnover >= turnover_floor': '발화 — 15분봉이 트리거를 돌파 · 상대 거래량 2배 이상 · 장중 누적 거래대금이 하한 이상',
    trigger_level_break_intraday: '무효 — 장중 트리거 레벨 재이탈',
  },
  invalidationKind: {
    PRICE_STOP: '가격 손절',
    THESIS: '논지 무효',
    CAPITAL_PLAN: '자금 계획',
    DATA_VALIDITY: '데이터 유효성',
  },
  approachRoute: {
    NEUTRAL: '중립 접근',
  },
  /** S04 시나리오 생산자의 두 관문(factory.rs 거부 순서) — 이름은 관문, 통과·미달은 서버 `passed`. */
  scenarioGate: {
    STALE_BREAKOUT: '돌파 신선도',
    ENTRY_UNREACHABLE: '트리거 도달 가능성',
  },
  /** §18.1 청산 분류 — 러너 매도 사유 + 그때의 손절(최초·올림·TP1 뒤 본전·TP2 뒤 추적)으로 서버가 정한 코드. */
  altExitRule: {
    CLIMAX_EMA20_3ATR: '과열 전량 익절(종가가 20일 평균 + 3 ATR 위)',
    CLIMAX_EMA20_4ATR: '과열 전량 익절(종가가 20일 평균 + 4 ATR 위)',
    ONEIL_25PCT_15S: '진입 15거래일 안 +25% 전량 익절',
    RUN_7OF8_15PCT: '8일 중 7일 상승 ∧ +15% 전량 익절',
  },
  exitClass: {
    INITIAL_STOP: '최초 손절',
    RAISED_STOP: '올린 손절',
    BREAKEVEN_STOP: 'TP1 뒤 본전 손절',
    TRAIL_STOP: '추적 손절',
    PROFIT_STOP: '평단 위로 올린 손절선 익절',
    STOP_UNCLASSIFIED: '손절(손절값 기록 없음)',
    PROTECTION_FALLBACK: '보호 기한 청산',
    ADVERSE_DISCLOSURE: '악재 공시 청산',
    GIVEBACK: '수익 반납 청산',
    REVERSE_SIGNAL: '역신호 청산',
    ANTICIPATORY_STOP: '선제 손절(구조 이탈 지속)',
    FAILED_BREAKOUT: '실패 돌파 청산(15분봉 종가가 피벗 − 버퍼 아래, 돌파 봉 저가 이탈 뒤)',
    PM_TP_ZONE_REJECT: '강한 저항 존 거부 — 평단 위 익절(15분봉 종가가 존 하단 − 버퍼 아래)',
    CLOSE_CONFIRM_BREAK: '종가 확정 구조 이탈 청산',
    THESIS_INVALIDATED: '시나리오 무효 청산',
    TAKE_PROFIT_1: '1차 익절',
    TAKE_PROFIT_2: '2차 익절',
    TARGET_REACHED: '계획 목표가 도달 청산',
    EXIT_BY_AVG_STOP_LOSS: '무효화 확정 — 평단 아래 손절 청산',
    EXIT_BY_AVG_TAKE_PROFIT: '무효화 확정 — 평단 이상 익절·본절 청산',
    TIME_STOP: '시간 손절',
    HOLDING_LIMIT: '보유 한도 청산',
    HUMAN: '수동 청산',
    UNKNOWN: '청산 사유 기록 없음',
  },
  exitFamily: {
    STOP: '손절류',
    PROFIT: '익절류',
    SIGNAL: '신호',
    TIME: '시간',
    HUMAN: '수동',
    UNKNOWN: '청산 계열 기록 없음',
  },
  /** 판정표 review_verdict.v1 의 행 이름(배지) — 문장은 서버 `text`. */
  verdict: {
    NEGATIVE_EXPECTANCY: '기대값 음수',
    POSITIVE_EXPECTANCY: '기대값 양수',
    LOW_EXIT_CAPTURE: '청산 효율 낮음',
    STOP_TOO_TIGHT: '손절 촘촘',
    EARLY_TAKE_PROFIT: '익절 이름',
    TIME_STOP_PREMATURE: '시간 손절 뒤 상승',
    TIME_STOP_PROTECTIVE: '시간 손절이 하락 피함',
    ENTRY_FILTER_COSTLY: '놓친 기회 큼',
    ENTRY_FILTER_PROTECTIVE: '미진입이 손실 피함',
    WAITING_COSTLY: '대기가 놓친 R 큼',
    WAITING_PROTECTIVE: '대기가 피한 R 큼',
    STARTER_ONLY_FAVORED: '스타터만이 앞섬',
    ACTIVE_RULE_FAVORED: '현행 규칙이 앞섬',
    BALANCED: '같음',
  },
  verdictStatus: {
    FIRED: '해당',
    NOT_FIRED: '해당 없음',
    INSUFFICIENT_SAMPLE: '표본 부족',
  },
  reviewStage: {
    SCENARIO: '시나리오 전 탈락',
    TRIGGER: '트리거 전 탈락',
    FILL: '체결 전 탈락',
  },
  funnelDrop: {
    OPEN: '진행 중',
    HORIZON_EXPIRED: '기간 만료',
    STRUCTURE_LOST: '구조 이탈',
    EVIDENCE_STALE: '근거 낡음',
    THESIS_INVALIDATED: '논지 무효',
    GRADE_DEMOTED: '등급 강등',
    SUPERSEDED: '다른 후보로 대체',
    LOT_CLOSED: '포지션 종료',
  },
  pathKind: {
    DETECTOR: '검출기',
    DISCOVERY_AXIS: '발견 축',
    SETUP: '셋업',
    UNKNOWN: '진입 경로 기록 없음',
  },
  pathBasis: {
    RECOMPUTED_D1: '발견일 일봉으로 검출 함수 재계산',
    CANDIDATE_RECORD: '후보 기록',
    STRUCTURAL_SCOPE: '후보의 구조 범위(셋업 쌍)',
    NONE: '근거 없음',
  },
  pathStatus: {
    COMPLETE: '보유 구간 일봉 완결',
    PARTIAL: '일부 일봉만',
    MISSING: '일봉 없음',
  },
  reviewPeriod: {
    TODAY: '오늘',
    WEEK: '주',
    MONTH: '월',
    ALL: '전체',
  },
  reviewScope: {
    KR: '국장',
    US: '미장',
    ALL: '통합',
  },
  /** 일정 행 `market` = 발표 국가·통화권(원천 FairEconomy 는 통화 코드로 적는다). */
  calendarRegion: {
    US: '미국',
    KR: '한국',
    JPY: '일본',
    EUR: '유로존',
    CNY: '중국',
  },
  /**
   * 경제지표 코드 → 무엇을 재는 지표인지 한 줄(표준 정의 — 해석·전망 아님). 국가가 코드에 없는 지표는 국가를 쓰지 않는다
   * (같은 코드가 다른 나라 행에 올 수 있다 — 국가는 팝업 머리줄의 `market`).
   */
  macroIndicator: {
    NFP: '비농업 부문 고용자 수의 전월 대비 증감 — 고용 경기',
    PPI: '생산자물가지수 — 생산자가 받는 판매 가격의 변화(도매 물가)',
    CPI: '소비자물가지수 — 소비자가 사는 상품·서비스 가격의 변화',
    CORE_CPI: '근원 소비자물가 — 식품·에너지를 뺀 소비자 물가의 변화',
    GDP: '국내총생산 — 경제 전체가 만든 부가가치(성장률)',
    PCE: '개인소비지출 물가 — 가계 소비 전반의 가격 변화',
    SPPI_Y_Y: '기업 서비스 가격지수 전년 대비 — 기업끼리 사고파는 서비스(운송·광고·리스 등) 가격의 변화',
    SPANISH_FLASH_CPI_Y_Y: '스페인 소비자물가 속보치 전년 대비',
    ITALIAN_10_Y_BOND_AUCTION: '이탈리아 10년 국채 입찰 — 낙찰 금리와 응찰 수요',
    INDUSTRIAL_ACTIVITY: '산업활동동향 — 생산·소비·투자의 월간 흐름',
    PRELIM_INDUSTRIAL_PRODUCTION_M_M: '광공업 생산 예비치 전월 대비 — 공장·광산 생산량의 변화',
    RETAIL_SALES_Y_Y: '소매판매 전년 대비 — 소매점 매출로 본 소비 경기',
    MANUFACTURING_PMI: '제조업 구매관리자지수 — 기업 설문, 50 위 = 확장 · 아래 = 수축',
    NON_MANUFACTURING_PMI: '비제조업 구매관리자지수 — 서비스·건설 기업 설문, 50 위 = 확장 · 아래 = 수축',
    RATINGDOG_MANUFACTURING_PMI: '민간(RatingDog · S&P Global) 제조업 구매관리자지수 — 50 위 = 확장 · 아래 = 수축',
    RATINGDOG_SERVICES_PMI: '민간(RatingDog · S&P Global) 서비스업 구매관리자지수 — 50 위 = 확장 · 아래 = 수축',
    HOUSING_STARTS_Y_Y: '주택 착공 전년 대비 — 건설 경기',
    GERMAN_IMPORT_PRICES_M_M: '독일 수입물가 전월 대비 — 들여오는 원자재·상품 가격의 변화',
    GERMAN_RETAIL_SALES_M_M: '독일 소매판매 전월 대비 — 소비 경기',
    GERMAN_PRELIM_CPI_M_M: '독일 소비자물가 예비치 전월 대비',
    FRENCH_CONSUMER_SPENDING_M_M: '프랑스 가계 소비지출 전월 대비',
    FRENCH_PRELIM_CPI_M_M: '프랑스 소비자물가 예비치 전월 대비',
    GERMAN_UNEMPLOYMENT_CHANGE: '독일 실업자 수 전월 대비 증감',
    ITALIAN_PRELIM_CPI_M_M: '이탈리아 소비자물가 예비치 전월 대비',
    GERMAN_10_Y_BOND_AUCTION: '독일 10년 국채 입찰 — 낙찰 금리와 응찰 수요',
    TANKAN_MANUFACTURING_INDEX: '일본은행 단칸(기업 단기경제관측) 제조업 업황 — "좋다" 비율 − "나쁘다" 비율',
    TANKAN_NON_MANUFACTURING_INDEX: '일본은행 단칸(기업 단기경제관측) 비제조업 업황 — "좋다" 비율 − "나쁘다" 비율',
    FINAL_MANUFACTURING_PMI: '제조업 구매관리자지수 확정치 — 50 위 = 확장 · 아래 = 수축',
    SPANISH_MANUFACTURING_PMI: '스페인 제조업 구매관리자지수 — 50 위 = 확장 · 아래 = 수축',
    ITALIAN_MANUFACTURING_PMI: '이탈리아 제조업 구매관리자지수 — 50 위 = 확장 · 아래 = 수축',
    FRENCH_FINAL_MANUFACTURING_PMI: '프랑스 제조업 구매관리자지수 확정치 — 50 위 = 확장 · 아래 = 수축',
    GERMAN_FINAL_MANUFACTURING_PMI: '독일 제조업 구매관리자지수 확정치 — 50 위 = 확장 · 아래 = 수축',
    ITALIAN_MONTHLY_UNEMPLOYMENT_RATE: '이탈리아 월간 실업률',
    UNEMPLOYMENT_RATE: '실업률 — 경제활동인구 가운데 실업자 비율',
    SPANISH_10_Y_BOND_AUCTION: '스페인 10년 국채 입찰 — 낙찰 금리와 응찰 수요',
    FRENCH_10_Y_BOND_AUCTION: '프랑스 10년 국채 입찰 — 낙찰 금리와 응찰 수요',
    TOKYO_CORE_CPI_Y_Y: '도쿄 근원 소비자물가(신선식품 제외) 전년 대비 — 전국 물가보다 먼저 나온다',
    MONETARY_BASE_Y_Y: '본원통화 전년 대비 — 중앙은행이 공급한 현금·지급준비금 규모',
    SPANISH_UNEMPLOYMENT_CHANGE: '스페인 실업자 수 전월 대비 증감',
    ITALIAN_RETAIL_SALES_M_M: '이탈리아 소매판매 전월 대비 — 소비 경기',
    CORE_CPI_FLASH_ESTIMATE_Y_Y: '근원 소비자물가 속보치 전년 대비 — 에너지·식품 등 변동 큰 품목 제외',
    CPI_FLASH_ESTIMATE_Y_Y: '소비자물가 속보치 전년 대비',
    EMPLOYMENT: '고용동향 — 취업자 수·실업률의 월간 발표',
  },
  indexKind: {
    INDEX: '지수',
    FUTURES: '선물',
    FX: '환율',
    VOLATILITY: '변동성 지수',
    SENTIMENT: '심리 지표',
  },
  indexSession: {
    OPEN: '거래 중',
    CLOSED: '거래 닫힘',
  },
  /** §19.2 전망 상태 — PARTIAL = 일봉이 직전 거래일보다 오래됐거나 S04 판정 불가. */
  outlookStatus: {
    READY: '최신',
    PARTIAL: '일부만',
    NOT_READY: '판정 불가',
  },
  /** `outlook.pattern.v1` 대표 코드(돌파 → 박스 → 추세 템플릿 순). */
  outlookPattern: {
    BREAKOUT_LIVE: '최근 돌파',
    BOX_BASE: '박스권 베이스',
    TREND_TEMPLATE: '상승 추세(정배열)',
    NO_PATTERN: '뚜렷한 패턴 없음',
    NOT_READY: '일봉 부족 — 판정 불가',
  },
  /** 꿀종목(HIDDEN_GEM) 등급 — 러너 커널 등급 그대로. */
  outlookGem: {
    GRADE_A: '꿀종목 A',
    GRADE_B: '꿀종목 B',
    GRADE_C: '꿀종목 아님(C)',
    UNDECIDED: '꿀종목 등급 미정',
    NOT_READY: '꿀종목 판정 불가',
  },
  /** `outlook.acc_eligibility.v1` — 모아가기 신규 편입 자격(게이트 ∧ 등급 A ∧ 논지 유지). */
  outlookAcc: {
    MET: '모아가기 편입 자격 있음',
    NOT_MET: '모아가기 편입 자격 없음',
    UNKNOWN: '모아가기 편입 판정 불가',
    NOT_READY: '모아가기 편입 판정 보류',
  },
  outlookVerdict: {
    MET: '충족',
    NOT_MET: '미충족',
    UNKNOWN: '판정 불가',
  },
  outlookGate: {
    PASS: '통과',
    FAIL: '미통과',
  },
  outlookTrend: {
    ALIGNED: '이동평균 정배열(50 > 150 > 200)',
    RISING: '200일선 상승(22거래일 전 대비)',
    NEAR_HIGH: '52주 고가 −25% 이내',
  },
  outlookSummary: {
    NONE: '요약 없음',
    QUEUED: '요약 생성 대기',
    RUNNING: '요약 생성 중',
    READY: 'AI 요약',
    FAILED: '요약 실패',
    LLM_UNAVAILABLE: '로컬 AI 요약 불가',
    UNAVAILABLE: '요약 저장소를 읽지 못함',
  },
  outlookTopic: {
    PATTERN: '차트 패턴',
    SCENARIO: '가능한 시나리오',
    HORIZON: '관점별 유불리',
    HIDDEN_GEM: '꿀종목 여부',
    WATCH: '확인할 것',
  },
  outlookSource: {
    LAKE_D1: 'lake 완료 일봉',
    RUNNER_KERNEL: '러너 판정 커널',
    S04_PACKAGE: 'S04 전략 패키지',
    ACC_INPUTS: '꿀종목 입력 스냅샷',
    HORIZON_SCORES: '저장 지평 점수',
    RULE: '전망 규칙표',
    STRATEGY_CANON: '전략 정본',
  },
  outlookBasis: {
    ANALYSIS: '종목분석 정본 기준',
    DEEP_ANALYSIS: '심층 종목분석 기준',
  },
  planStatus: {
    PLAN: '조건부 계획',
    NO_PLAN: '시나리오 없음',
    NOT_READY: '판정 불가',
  },
  lastPriceBasis: {
    LIVE: '실시간 체결',
    M1_CLOSE: '분봉 종가',
    D1_CLOSE: '일봉 종가',
  },
  planCoordinates: {
    RUNNER_CANDIDATE: '러너 후보 좌표',
    REQUEST_EVALUATION: '같은 규칙 분석용 계산',
    DESK_PATTERN: '종목 패턴 시나리오',
  },
  /** 구조가 서지 않은 셋업의 첫 실패 조건(02 SB-69 — `stock_data::screen::setups::ABSENT_CAUSES` 고정 104개, 수치는 서버 원문). */
  setupAbsentCause: {
    BARS_SHORT: '일봉 수 부족 — 검출기가 읽을 봉이 모자람',
    DAYS_MISMATCH: '봉과 거래일 목록의 길이가 다름 — 입력 불일치',
    NO_ATR: 'ATR 없음 — 변동폭을 셀 봉이 모자람',
    LEVELS_INVALID: '구조는 섰으나 가격선이 H < X < E 순서가 아님',
    STRUCTURE_NOT_FORMED: '판정 봉까지 구조가 서지 않음',
    DETECTOR_ERROR: '검출기 오류(원문은 수치 칸)',
    INVALID_BARS: '봉 값이 유효하지 않음(유한한 양수가 아님)',
    VOLUME_ZERO: '거래량 0 — 거래량 기준선을 셀 수 없음',
    NO_52W_HIGH_NEAR: '52주 고가 근처가 아님',
    BASE_TOO_WIDE: '52주 고가 근처지만 베이스 폭이 넓음',
    BOX_NOT_FOUND: '박스(가로 횡보)를 찾지 못함',
    CLOSE_UNDER_TREND_MA: '종가가 추세 이동평균 아래',
    BOX_TOUCHES_SHORT: '박스 상단·하단 접촉 횟수 부족',
    BOX_TOO_NARROW: '박스 폭이 너무 좁음',
    BOX_TOO_WIDE: '박스 폭이 너무 넓음',
    BOX_NOT_ALTERNATING: '박스 상단·하단 접촉이 번갈아 나오지 않음',
    NOT_NEAR_BOX_TOP: '박스 안이지만 상단 근처가 아님',
    NOT_IN_BOX: '가격이 박스 안에 있지 않음',
    BOX_BOTTOM_FAR: '박스 하단에서 준비 거리(ATR) 밖',
    NO_CONTRACTION: '변동 수축이 없음(수축 횟수 부족)',
    TREND_TEMPLATE_FAIL: '추세 템플릿 조건 불충족',
    NO_TEMPLATE_READING: '추세 템플릿을 읽지 못함',
    NO_BASE: '베이스 없음 — 닿는 거리 안에 스윙 고점이 없음',
    ABOVE_BASE_START: '이미 베이스 시작점 위',
    TOO_MANY_CONTRACTIONS: '수축 횟수가 너무 많음',
    CONTRACTIONS_NOT_TIGHTENING: '수축이 갈수록 좁아지지 않음',
    FINAL_CONTRACTION_WIDE: '마지막 수축이 좁지 않음(첫 수축보다 얕지 않음)',
    NO_VOLUME_DRYUP: '거래량 마름 없음(두 번째 저점 거래량이 가볍지 않음)',
    BASE_LOW_UNDERCUT: '마지막 수축 저점(또는 두 번째 저점)을 깸',
    NO_CUP: '컵이 없음',
    NO_RIGHT_RIM: '컵의 오른쪽 테두리가 없음',
    RIGHT_RIM_LOW: '컵의 오른쪽 테두리가 너무 낮음',
    CUP_TOO_SHORT: '컵 기간이 너무 짧음',
    CUP_DEPTH_OUT_OF_RANGE: '컵 깊이가 범위 밖',
    HANDLE_TOO_SHORT: '손잡이 기간이 너무 짧음',
    HANDLE_TOO_DEEP: '손잡이가 너무 깊음',
    HANDLE_LOW_IN_CUP: '손잡이가 컵 아래쪽 절반에 있음',
    BASE_TOO_SHORT: '베이스 기간이 너무 짧음',
    BASE_TOO_DEEP: '베이스가 너무 깊음',
    NO_PRIOR_ADVANCE: '앞선 상승(선행 추세)이 없음',
    NO_W_SHAPE: '왼쪽 고점 뒤 W 모양이 아님',
    MIDDLE_PEAK_HIGH: 'W 가운데 고점이 왼쪽 고점 아래가 아님',
    SECOND_LOW_BROKE: '두 번째 저점이 첫 저점을 깸',
    CLOSE_UNDER_SMA200: '종가가 200일 이동평균 위가 아님',
    MA_NOT_RISING: '이동평균이 오르지 않음(200일선 하락 · 30주선 상승 아님)',
    NO_HIGHER_LOWS: '저점이 높아지지 않음',
    CLOSE_UNDER_EMA20: '종가가 EMA20 아래(0.25 ATR 넘게)',
    FLAG_TOO_SHORT: '깃발 기간이 너무 짧음(고점 뒤 4봉 미만)',
    NO_POLE: '깃대 없음(깃대 저점의 1.9배까지 오르지 않음)',
    FLAG_TOO_DEEP: '깃발이 너무 깊음',
    S1_SKIP_AFTER_WIN: '직전 같은 신호가 이겨 이번 신호는 건너뜀(S1 규칙)',
    BREAKOUT_NOT_FRESH: '돌파가 새롭지 않음 — 이미 진입선 위',
    CHANNEL_HIGH_FAR: '채널 고가에서 멀리 있음',
    WEEKS_SHORT: '완성 주봉 수 부족',
    CLOSE_UNDER_MA30W: '주봉 종가가 30주 평균 아래',
    VOLUME_LOW: '거래량이 기준 배수에 못 미침',
    BASE_HIGH_FAR: '베이스 고가에서 일봉 ATR 3배 넘게 아래',
    NO_PIVOT: '수렴선을 그을 피벗이 모자람',
    NOT_CONVERGING: '선이 수렴하지 않음(띠 폭이 첫 피벗 때의 0.8배 이하가 아님)',
    PIVOT_OFF_LINE: '피벗이 선에서 벗어남',
    CLOSES_OUTSIDE: '첫 피벗 뒤 띠 밖 종가(0.25 ATR 넘게)가 2번 이상',
    RISING_WEDGE: '상승 쐐기(아래로 이탈이 잦은 모양) — 이 셋업 아님',
    NO_RECENT_BREAKOUT: '최근 돌파가 없음',
    LEVEL_FAR: '레벨에서 멀리 있음',
    VOLUME_NOT_LIGHTER: '되돌림 거래량이 가볍지 않음',
    NO_ZONES: '존을 만들지 못함',
    NO_SUPPORT_ZONE: '지지 존이 없음',
    NO_ZONE_IN_REACH: '닿는 거리 안에 지지 존이 없음',
    ZONE_FLIPPED: '존이 역할 전환된 상태 — 지지 존 셋업 대상 아님',
    ZONE_NOT_FLIPPED: '존이 역할 전환되지 않음 — 전환 재시험 셋업 대상 아님',
    NOT_UPTREND: '상승 추세가 아님',
    NO_CONFLUENCE: '겹치는 근거(합류)가 없음',
    NO_ADX_READING: 'ADX 를 읽지 못함',
    ADX_LOW: 'ADX 30 이하',
    ADX_NOT_RISING: 'ADX 가 오르지 않음',
    NO_EMA20_TOUCH: '저가가 EMA20 에 닿지 않음',
    MA_TOUCHED: '저가가 이동평균에 닿음 — 이 셋업의 이동평균 조건과 맞지 않음',
    MA_FAR: '이동평균에서 멀리 있음',
    NO_SWING_LOW: '스윙 저점이 없음',
    EMA10_MET_FIRST: 'EMA10 에 먼저 닿음 — EMA21 되돌림 아님',
    NOT_FIRST_TOUCH: '돌파 뒤 첫 접촉이 아님',
    NO_PULLBACK: '되돌림이 없음',
    NOT_H2: '두 번째 반등 시도(H2)가 아님',
    SIGNAL_BAR_HIGHER: '신호 봉이 직전보다 높음',
    MONEY_FLOOR_UNSTATED: '거래대금 하한이 주어지지 않아 판정하지 못함',
    MONEY_FLOOR: '거래대금 하한 미달',
    NO_SURGE: '급등이 없음',
    NOT_PULLBACK: '급등 뒤 되돌림이 아님',
    NO_TESTED_SUPPORT: '시험된 지지가 없음',
    NO_SPRING: '지지 아래 찌르기(스프링)가 없음',
    NOT_RECLAIMED: '지지(기준선)를 되찾지 못함',
    NO_BREAKDOWN: '지지 이탈이 없음',
    SUPPORT_TOO_RECENT: '지지가 너무 최근에 생김',
    NO_TREND_READING: '추세를 읽지 못함',
    NOT_DOWNTREND: '하락 추세가 아님',
    PRIOR_CLOSE_OVER_REF: '전일 종가가 되찾을 기준선 위',
    CRR_SOFT_SHORT: '하락 추세·기준선 되찾기·거래량은 충족했으나 CRR 검출기의 나머지 조건 미충족',
    RSI2_NOT_OVERSOLD: 'RSI(2) 10 이상 — 과매도 아님',
    NO_GAP: '갭이 없음(조건 크기 미달)',
    EXTENDED_BEFORE_GAP: '갭 전 63일 동안 이미 30% 넘게 오름',
    NO_RECENT_EPISODIC_PIVOT: '최근 에피소딕 피벗(갭 급등)이 없음',
    NOT_GREEN_CLOSE: '양봉 마감이 아님',
    WEAK_RECOVERY: '회복이 약함(60% 미만)',
    NOT_UNDER_PRIOR_LOW: '시가가 전일 저가 아래가 아님',
  },
  /** 종목 패턴 시나리오가 없는 이유(서버 `desk_pattern.causes` · 쌍의 `cause` 코드). */
  deskPatternCause: {
    NO_SETUP_MATCH: '맞는 셋업 쌍 없음',
    D1_HISTORY_SHORT: '일봉 이력 부족',
    NO_LAKE_D1: '레이크 일봉 없음',
    KERNEL_INPUT: '판정 입력을 읽을 수 없음',
    CALENDAR_UNKNOWN: '거래일 달력이 판정 봉 날짜나 만료(5거래일)까지의 날을 개장일로 싣지 않음',
    UNSUPPORTED_PLAYBOOK: '플레이북 공장이 그리지 않는 쌍(이벤트)',
    NO_V2_PACKAGE_FOR_PAIR: '이 쌍을 덮는 활성 패키지 없음',
    LEVEL_FACT_MISSING: '레벨 사실 없음 — 러너의 합류 레벨이 데스크가 읽는 러너 사실에 없어 셋업의 무효화선으로 그림',
    LEVEL_FACT_NOT_PUBLISHED: '러너가 이 종목의 합류 레벨(CONFLUENCE)을 게시하지 않음 — 러너 종목이 아니거나 첫 표시 회차 전, 셋업의 무효화선으로 그림',
    LEVEL_FACT_NOT_HEALTHY: '러너의 합류 레벨 품질이 정상이 아님(품질은 뒤 꼬리) — 셋업의 무효화선으로 그림',
    LEVEL_FACT_UNREADABLE: '러너의 합류 레벨을 읽지 못함(까닭은 뒤 꼬리) — 셋업의 무효화선으로 그림',
    NEAREST_MISS: '가장 가까운 셋업 — 구조는 섰으나 판정 가드에 걸림',
    NO_STRUCTURE: '판정 봉까지 어느 쌍의 구조(베이스·박스·피벗·존)도 서지 않음',
    CLOSE_BELOW_X: '종가가 무효선 X 아래 — 구조가 깨짐',
    LOW_AT_H: '판정 봉 저가가 손절선 H 에 닿음 — 그날 셋업이 무효',
    BEYOND_CHASE_CAP: '돌파선을 추격 상한 넘게 지나감 — 진입선이 이미 뒤에 있음',
    LIVE_ABSENT: '실시간 체결 없음',
    LIVE_NOT_NEWER: '실시간 체결이 판정 일봉보다 새롭지 않음',
    LIVE_FINER_THAN_LANE: '실시간 가격이 일봉 단위로 정확히 옮겨지지 않음',
    LIVE_NO_STATE_DIR: '수집기 상태 폴더 미지정',
    LIVE_CACHE_UNREADABLE: '수집기 실시간 캐시를 읽을 수 없음',
    M1_CLOSE_ABSENT: '판정일 뒤 분봉 없음',
    M1_CLOSE_NOT_NEWER: '분봉이 판정 일봉보다 새롭지 않음',
    M1_CLOSE_FINER_THAN_LANE: '분봉 가격이 일봉 단위로 정확히 옮겨지지 않음',
    M1_UNREADABLE: '레이크 분봉을 읽을 수 없음',
    STOP_TOO_WIDE: '손절 폭 상한 초과',
    SETUP_NOT_LIVE: '셋업이 살아 있지 않음',
    NO_INVALIDATION_STRUCTURE: '무효화 구조 없음',
    DEGENERATE_STOP: '손절선이 진입과 너무 가까움',
  },
  planLeg: {
    STARTER: '스타터',
    MAIN: '본진입',
    LEG2: '2차',
    LEG3: '3차',
  },
  planLegSource: {
    structure: '아래 지지 레벨',
    atr: 'ATR 바닥',
    retrace_band: '되돌림 구간',
    band: '트리거 아래 밴드',
    trigger: '트리거 돌파',
  },
  planCondition: {
    ARM: '무장',
    TRIGGER: '진입 신호',
    FAMILY: '가격 행동 유형',
    ORDER: '주문',
  },
  planAgainst: {
    NOT_TRACKED: '러너 유니버스 밖',
    BARS_STALE: '일봉 늦음',
    GRADE_UNKNOWN: '등급 없음',
    GRADE_AXES_MISSING: '등급 결손 축',
    GRADE_NOT_A: '등급 A 아님',
    GRADE_UNDECIDED: '등급 미확정',
    FAMILY_NOT_ELIGIBLE: '가격 행동 유형 불일치',
    EDGE_NO_ESTIMATE: '표본 부족',
    EDGE_LOW_SAMPLE: '표본 적음',
    EDGE_CI_LOW: '구간 하단 낮음',
    TRIGGER_ZONE_REJECTS: '트리거 존 되밀림',
    RESISTANCE_IN_CHASE: '추격 구간 저항',
    RESISTANCE_BEFORE_TP1: '1차 익절 전 저항',
    STOP_TOO_WIDE: '손절 폭 상한 초과',
    STRUCTURE_BEAR: '하락 구조',
    PIN_NOT_ACTIVE: '활성 판본 아님',
    SCENARIO_WEAKENED: '약화 기록',
    X_CONFIRM_NOT_READY: 'X 종가 확인 없음',
  },
  /** 계좌의 실행 장소(서버 `venue_kind` — 저장된 실행 모드에서 정함). */
  venue: {
    SHADOW: 'Shadow 가상 장부',
    KIS_PAPER: 'KIS 모의투자',
    REPLAY: '재현',
    LIVE_DRY_RUN: '실전 모의',
    LIMITED_LIVE: '제한 실거래',
    PRODUCTION_LIVE: '실거래',
    UNKNOWN: '실행 장소 미확인',
  },
  /** execd 모의 venue 상태(`paper_venue_status.v1` state). */
  venueState: {
    ENABLED: '열림',
    DISABLED: '열리지 않음',
  },
  /** 모의 venue 를 열지 않은 사유 코드(execd `PAPER_*`). */
  paperReason: {
    PAPER_ORDER_FEATURE_ABSENT: '주문 기능 없는 빌드',
    PAPER_ISOLATION_REQUIRED: '격리된 서비스 계정 필요',
    PAPER_ENV_MISSING: '모의 환경 파일 없음',
    PAPER_ENV_FORBIDDEN_KEY: '모의 환경 파일에 금지된 키',
    PAPER_ENV_INVALID: '모의 환경 파일 형식 오류',
    PAPER_DUPLICATE_ACCOUNT: '계좌 중복 선언',
    PAPER_SERVICE_START_FAILED: '브로커 서비스 시작 실패',
    PAPER_VENUE_REFUSED: '모의 venue 가 거부함',
  },
  /** 상태 파일에 이 계좌가 어떻게 있는지(서버 `venue.status`). */
  venueReport: {
    REPORTED: 'execd 보고 있음',
    NOT_DECLARED: '모의 venue 미선언',
    NOT_REPORTED: '선언됐으나 execd 보고 없음',
    UNREADABLE: '상태 파일을 읽지 못함',
  },
  fileFreshness: {
    FRESH: '최신',
    STALE: '낡음',
    NOT_JUDGED: '낡음 판정 없음',
  },
  /** 확인 필요 주문의 출처(서버 `unknown_orders[].source`). */
  unknownSource: {
    ORDER_UNKNOWN_RECOVERY: '주문 상태 확인 필요(복구)',
    SUBMIT_UNKNOWN: '전송했으나 응답 불명',
    SUBMIT_PENDING: '전송 후 응답 대기',
    VENUE_MANUAL_INTERVENTION: '모의 venue 가 운영자에게 넘김',
    RECONCILE_MANUAL_INTERVENTION: '대사가 운영자 확인 요청',
  },
  /** execution_reconcile 상태. */
  reconcileState: {
    MATCHED: '일치',
    LAGGING: '반영 지연',
    DIVERGED_KNOWN: '불일치(원인 앎)',
    DIVERGED_UNKNOWN: '불일치(원인 코드 없음)',
    RECOVERING: '복구 중',
    MANUAL_INTERVENTION_REQUIRED: '운영자 확인 필요',
  },
  /** 서버가 계산한 값의 상태(대회 조건 · 수익률). */
  conditionStatus: {
    READY: '계산됨',
    PARTIAL: '일부만 판정',
    NOT_READY: '계산 불가',
    LIVE: '최신',
    STALE: '기준 낡음',
  },
  /** 보유 종목이 어느 쪽에 있는지(서버 `holdings[].presence`). */
  presence: {
    BOTH: '양쪽',
    PAPER_ONLY: '모의만',
    SHADOW_ONLY: 'Shadow 만',
  },
  /** 러너가 모의 계좌를 계획하는지(`paper_account_status.v1` state). */
  runnerPaperState: {
    OPEN: '러너 편입',
    EXCLUDED: '러너 제외',
  },
  /** 러너가 모의 계좌를 뺀 사유 코드(`PAPER_ACCOUNT_*`). */
  runnerPaperReason: {
    PAPER_ACCOUNT_NOT_OPENED: '모의 장부 미개설',
    PAPER_ACCOUNT_HOLDINGS_PRESENT: '브로커 잔고에 보유 종목 있음',
  },
  /** 러너 상태 파일에 이 계좌가 어떻게 있는지(서버 `accounts[].status`). */
  runnerReport: {
    REPORTED: '러너 기록 있음',
    NOT_REPORTED: '선언됐으나 러너 기록 없음',
    UNREADABLE: '러너 상태 파일을 읽지 못함',
  },
  /** 모의 계좌 선언 상태(서버 `status`). */
  paperDeclaration: {
    DECLARED: '모의 계좌 선언됨',
    NOT_DECLARED: '모의 계좌 미선언',
    UNREADABLE: '선언 여부 확인 불가',
    NOT_CONFIGURED: '러너 상태 폴더 미지정',
  },
  planStarter: {
    STARTER_IMMEDIATE: '지금 조건 충족',
    GRADE_UNKNOWN: '등급 없음',
    GRADE_INELIGIBLE: '등급 A 아님',
    SOURCE_UNKNOWN: '출처 미확인',
    SOURCE_INELIGIBLE: '출처 불충족',
    EXTENDED: '과열',
    NON_POSITIVE_LEVELS: '가격 값 이상',
    ALREADY_CROSSED_ANCHOR: '이미 트리거 이상',
    THESIS_INVALIDATED_BELOW_ANCHOR: '기준선 아래',
    OUTSIDE_PROXIMITY_BAND: '밴드 밖',
  },
  /** 계획 모델 — 시나리오가 고정된 판본의 패키지가 정한다(서버 `package.plan_model`). */
  planModel: {
    X_MODEL: '무효화 모델(X·H)',
    STARTER_LADDER: '스타터 + 사다리',
    ONE_TRANCHE: '1트랜치',
    SETUP_LADDER: '셋업 분할매수(러너 계획)',
  },
  /** §4-1 무효화 모델의 규칙·청산 갈래·약화 기록(서버 `invalidation_model`) — 문장은 서버 것, 여기는 이름표만. */
  planInvalidation: {
    invalidation_line_close_break: '무효화선 X 종가 이탈',
    hard_stop_intraday_touch: '하드 손절 H 장중 터치',
    adverse_disclosure_block: '차단 악재 공시',
    EXIT_BY_AVG_STOP_LOSS: '평단 아래 손절 청산',
    EXIT_BY_AVG_TAKE_PROFIT: '평단 이상 익절·본절 청산',
    SCENARIO_WEAKENED: '약화(무효화 아님)',
    RECORDED: '기록 있음',
    NOT_RECORDED: '기록 없음',
    READY: '판정함',
    NOT_READY: '판정 안 함',
  },
  /** §3-2a 선정 품질 규칙이 MISSING 인 까닭(서버 `selection_quality.rules[].missing_reason` — 생산자 사유 행 rule_a_reason·rule_b_reason 그대로). */
  selectMissing: {
    outside_population: '모집단 밖',
    no_annual_statement: '공개된 연간 재무 없음',
    financial_input_missing: '규칙의 재무 입력 없음',
    no_score: '점수 계산 불가',
    not_produced: '규칙 행 없음',
    unrecorded: '사유 미기록 (이전 판본)',
    unlisted_reason_code: '생산자 표에 없는 사유 코드',
  },
  /** §3-2a 모집단 탈락 조건(서버 `selection_quality.ineligible` — 생산자 ineligible_bits 를 나눈 것). */
  selectIneligible: {
    no_bar: '그 세션 봉 없음',
    price_below_floor: '종가 1,000원 미만',
    turnover_below_floor: '20일 평균 거래대금 10억 원 미만',
    history_short: '한 구간 252세션 미달·단절',
    factor_uncomputable: '기술 지표 계산 불가',
  },
  /** §3-2a 재무 범위(서버 `selection_quality.fund_scope`). */
  selectScope: {
    consolidated: '연결',
    separate: '별도(연결 없음)',
  },
  /** 배당락일을 어디서 얻었나(서버 `ex_dividend.rows[].ex_date_basis`). */
  exDividendBasis: {
    STATED: '원천이 밝힌 날',
    RECORD_DATE_SETTLEMENT: '기준일로 계산(기준일 결제 거래일의 전 거래일)',
  },
  /** 배당 원천끼리 맞는지(서버 `ex_dividend.rows[].agreement`). */
  exDividendAgreement: {
    SINGLE_SOURCE: '원천 하나뿐',
    AGREED: '원천 일치',
    CONFLICTED: '원천끼리 다름',
  },
  /** 원천끼리 다른 칸(서버 `ex_dividend.rows[].conflict_fields`). */
  exDividendField: {
    cash: '1주당 배당금',
    ex_date: '배당락일',
    record_date: '배당 기준일',
  },
  /** 배당 원천(서버 `ex_dividend.rows[].sources` — 기업행위 원장의 source_id). */
  dividendSource: {
    kis_ksd: '예탁원 배당 일정',
    dart_ds005: 'DART 배당결정 공시',
    massive_ca: 'Massive 배당',
    tiingo_actions: 'Tiingo 배당락',
    kis_us_rights: 'KIS 해외 권리',
  },
};

/**
 * §22 운영 명령의 한 줄 영향(단추 아래 · 확인 2단의 영향 요약) — 러너 코드의 실제 동작을 옮긴 설명문이지 판정이 아니다
 * (stock-runtime `human::effect` · stock-host `service/durable/control.rs apply_human` · supervisor `follow_runtime` ·
 * STRATEGY §8 kill = 보호 청산은 게이트 밖). 허용 여부·사유·주의는 서버 값(`allowed`·`blank_reason`·`notice`)만 쓴다.
 */
export const COMMAND_EFFECT: Readonly<Record<string, string>> = {
  PAUSE_NEW_RISK: '새 진입만 멈춘다 · 보유 관리·보호 청산은 계속',
  RESUME_NEW_RISK: '신규 진입 재개 — 보유 관리는 계속',
  KILL_ACTIVATE: '신규 진입을 막고 일시정지도 켠다 · 대기 중 매수 주문은 취소 요청 · 보호 청산은 계속 · 해제는 수동(킬 해제 → 신규 진입 재개)',
  KILL_RELEASE: "긴급 차단(킬)만 풀린다 — 신규 진입 일시정지는 남아 있어 '신규 진입 재개'를 따로 해야 진입이 열린다",
  REQUEST_RECONCILE: '실행기(execd)에 장부 대사를 요청 · 주문 없음 · 매매 상태는 그대로',
  DRAIN: '신규 위험을 멈추고 정리 절차로 들어간다 · 감독기가 따라 스택을 내린다 · 다시 켜기는 커맨더 센터',
  STOP: 'DRAIN 과 같은 정리 절차 뒤 프로세스를 내리고 상태 폴더를 놓는다(즉시 끊기 아님) · 다시 켜기는 커맨더 센터',
};

export interface Term {
  /** 화면 글자 — 사전에 있으면 한국어, 없으면 원 코드. */
  text: string;
  /** 생산자 원 코드(툴팁). */
  code: string;
  known: boolean;
}

/**
 * 코드 한 개. `KIND:detail` 꼴(경보 `SECTION_BROKEN:instrument_workspaces`)은 앞부분만 번역하고 뒷부분은 원문으로 붙인다.
 * null·빈 문자열은 null(화면이 제 공백 규칙을 쓴다).
 */
/**
 * 한 사전에 없을 때 이어서 찾는 사전(앞이 이긴다). 태그 edge 표의 `tag` = 러너 후보 태그 레지스트리
 * (`stock_strategy::candidate_tags::registry`) — 그 태그 이름은 이미 화면 신호·엔진·검색식·Family·등급 축 사전에 있다.
 */
const FALLBACK: Partial<Record<Domain, readonly Domain[]>> = {
  tag: ['signal', 'engineVote', 'strategy', 'family', 'axis'],
};

/** `코드:꼬리` 의 꼬리를 옮길 사전 — 경보 꼬리는 구획 이름(`FALLBACK_IN_USE:kr_earnings` → "… · 국장 실적 일정"). */
const TAIL: Partial<Record<Domain, Domain>> = {
  alert: 'exportSection',
  // family_missing:value → "팩터군 없음 · 가치"
  exclusion: 'factorFamily',
};

/**
 * 사유 레지스트리(`reasons.ts`, 정본 `rust/stock-reasons/registry`)가 정본인 사전 → 그 칸에 사유를 쓰는 소유 id(앞이 이김 — 한 철자를
 * 여러 소유가 다른 뜻으로 쓰면 이 순서가 이 칸의 뜻을 정한다). 그 소유의 코드는 생성 사전에서 읽고, 이 파일의 같은 이름 사전에는
 * 레지스트리에 아직 없는 철자만 남긴다.
 */
const REGISTRY_OWNER: Partial<Record<Domain, readonly string[]>> = {
  noTrade: ['no_trade'],
};

export function term(domain: Domain, code: string | null | undefined): Term | null {
  if (code === null || code === undefined || code === '') return null;
  const [head, ...rest] = code.split(':');
  const owners = REGISTRY_OWNER[domain];
  const entry = owners === undefined ? null : reasonByCode(head, owners);
  if (entry !== null) {
    const tail = rest.join(':');
    const text = reasonTerm({ owner: entry.owner, code: head }).text;
    return { text: tail ? `${text} · ${tail}` : text, code, known: true };
  }
  const dict = [domain, ...(FALLBACK[domain] ?? [])].map((d) => DICT[d]).find((d) => Object.hasOwn(d, head));
  if (dict === undefined) return { text: code, code, known: false };
  const raw = rest.join(':');
  const tailDict = TAIL[domain] ? DICT[TAIL[domain]] : undefined;
  const tail = tailDict && Object.hasOwn(tailDict, raw) ? tailDict[raw] : raw;
  return { text: tail ? `${dict[head]} · ${tail}` : dict[head], code, known: true };
}

/** 코드 → 화면 글자(없으면 `empty`). 툴팁·원 코드가 필요 없는 자리(문장 조립)에 쓴다. */
export function say(domain: Domain, code: string | null | undefined, empty = '—'): string {
  return term(domain, code)?.text ?? empty;
}

/** 값 코드(대문자·밑줄 식별자 한 개)를 뜻 모를 자리에서 옮길 때 찾는 사전 순서 — 모호한 코드(PENDING 등)는 앞 사전이 이긴다. */
const VALUE_DOMAINS: readonly Domain[] = ['lane', 'status', 'basis', 'strategy', 'value', 'authority', 'importance', 'risk', 'freshness', 'style', 'sectorFlag'];
const CODE_RE = /^[A-Z][A-Z0-9_]*[A-Z0-9]$/;

/** 구조 렌더러의 문자열 값이 코드면 화면 말로(모르는 코드·코드가 아닌 글은 null — 원문 그대로 보인다). */
export function codeText(value: string): string | null {
  if (!CODE_RE.test(value)) return null;
  for (const d of VALUE_DOMAINS) {
    if (Object.hasOwn(DICT[d], value)) return DICT[d][value];
  }
  return null;
}

/** 세션 리포트 키 이름표 사전(구조 렌더러의 `labels`). */
export const REPORT_KEY_LABELS: Readonly<Record<string, string>> = DICT.reportKey;

/** 원 코드 툴팁 — 번역된 글자에는 "원 코드 X", 번역이 없으면 "번역 없음 — 생산자 원 코드". */
export function codeTip(t: Term | null): string | null {
  if (t === null) return null;
  return t.known ? `원 코드 ${t.code}` : `용어집에 아직 없는 코드 — 생산자 원문 ${t.code}`;
}
