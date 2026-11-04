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
  | 'stance'
  | 'deskPatternCause'
  | 'setupAbsentCause'
  | 'lastPriceBasis'
  | 'basis'
  | 'authority'
  | 'lane'
  | 'strategy'
  | 'style'
  | 'sectorFlag'
  | 'importance'
  | 'risk'
  | 'disclosureCategory'
  | 'disclosureEffect'
  | 'filingFindingCategory'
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
  | 'setupCause'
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
  // §17 시장 후보(단계 4) — 러너 후보 서랍의 검색식 관문·core 스크린·관심종목에 나온 코드.
  | 'gate'
  // ③(2026-10-14) 러너 후보 서랍 — 검색식 답 · 발견 태그 상태 · 태그 가족 · 등급 축 결과 · 화면 판독 상태 · 상대강도 횡단면 없음 까닭
  | 'screenerVerdict'
  | 'tagStatus'
  | 'tagFamily'
  | 'axisOutcome'
  | 'screenReading'
  | 'rsMiss'
  | 'runnerFunnel'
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
  // §18 entry_arms(U5 진입 반사실 갈래)
  | 'entryArmReason'
  | 'entryBasis'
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
  // G13 봇 판단 표(판단 층 judge_view)
  | 'judgeEntity'
  | 'judgeMachine'
  | 'judgeState'
  | 'instrumentClass'
  | 'fundStatus'
  | 'nportUnit'
  | 'nportAssetCat'
  | 'judgeAtom'
  | 'judgeTruth'
  | 'judgeRungKind'
  | 'symbolMasterCause'
  | 'rungStatus'
  | 'legState'
  | 'tpBasis'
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
  | 'earningsSource'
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
  // 러너 후보 등급·화면(candidate_grade — S04 §3-3 플레이북 점수 축·상태) · 요청형 시나리오(ui.scenario_request.v1)에 나온 코드
  | 'scoreAxis'
  | 'scoreState'
  | 'gradeAxisRule'
  | 'signal'
  // 자동매매 · 모의투자(DESK2, ui.runtime_paper.v1) — 실행 장소 · execd 모의 venue 상태 · 대회 조건
  | 'venue'
  | 'venueState'
  | 'paperReason'
  | 'venueReport'
  | 'fileFreshness'
  | 'unknownSource'
  | 'reconcileState'
  | 'orderPurpose'
  | 'saleOutcome'
  | 'holdingAgreement'
  | 'orderAgreement'
  | 'backupState'
  | 'conditionStatus'
  // 러너 모의 계좌(ui.runtime_paper_accounts.v1) — 러너 상태 파일 `paper_account_status.v1` 코드 · 선언 상태
  | 'runnerPaperState'
  | 'runnerPaperReason'
  | 'runnerReport'
  | 'paperDeclaration'
  | 'predicate'
  | 'floorSource'
  | 'scenarioVerdict'
  | 'scenarioState'
  | 'detector'
  | 'detectorReason'
  | 'rectState'
  | 'keyLevel'
  | 'guardExpr'
  | 'invalidationKind'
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
  | 'dividendSource'
  | 'alertKind'
  | 'alertTier'
  | 'alertGap'
  | 'alertAtBasis'
  | 'alertSource'
  | 'alertSourceStatus'
  | 'alertCause'
  | 'alertMuteRefusal'
  | 'interestRefusal'
  | 'interestLedgerStatus'
  | 'orderRefusal'
  | 'orderQtyBasis'
  | 'orderCapacitySource'
  | 'orderLimitCap'
  | 'sellSlotState'
  | 'sellSlotOrderKind'
  | 'sellSlotVenueState'
  | 'sellSlotTpKind'
  | 'sellSlotTpStatus'
  | 'sellSlotBandBasis'
  | 'sellSlotStopKind'
  | 'sellSlotReason'
  | 'orderQuoteBasis'
  | 'orderPriceSource'
  | 'orderStopSource'
  | 'orderQtySource'
  | 'orderRiskScope'
  | 'macroItem'
  | 'macroSection'
  | 'macroSource'
  | 'macroCadence'
  | 'macroUnit'
  | 'macroStaleRule'
  | 'macroOmittedItem'
  | 'deskGap'
  | 'flowStatus'
  | 'flowSide'
  | 'flowSideSource'
  | 'flowPrintRule'
  | 'flowBlock'
  // 결합 점수 C 의 스토리 S(T1.3a, FLOW-1018 §1-3 · `stock_strategy::playbook::story`) — 항목 · 맥락 · 상태 · 모르는 원인
  | 'storyItem'
  | 'storyContext'
  | 'storyState'
  | 'storyCause'
  // FLOW-1018 §1-7 '프로필'(T1, 10-18) — 보유 행 관리 칸(`management`)의 프로필 · 셋업 계열 · 강한 저항대 판정 · 확인 근거 · CVD 를 못 쓴 까닭 ·
  // 프로필을 정한 때 · 재매수 지지 · 판단 봉
  | 'tradeProfile'
  | 'setupFamily'
  | 'bandVerdict'
  | 'bandBasis'
  | 'bandWhy'
  | 'profileSource'
  | 'rebuySupport'
  | 'barTf'
  | 'entryStyle'
  // 자동매매 › 후보 — AI 최종 선정(DESK-1101 §5-4, `ui.ai_selection.v1`): 최종 등급 · 확신 · 봇과의 판단 · 보유 기간 · 일정 위험 · 시장 국면
  | 'aiGrade'
  | 'aiVerdict'
  | 'aiConfidence'
  | 'aiAgreement'
  | 'aiHorizon'
  | 'aiEventKind'
  | 'aiRegime'
  // 후보 장부의 단계(DESK-1101 §3-1 FR-1, `ui.ai_selection.v1` `stage` — 서버 `runtime/ledger.rs` 가 러너 사실에서 정함)
  | 'ledgerStage';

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
    UNAVAILABLE_VALIDATION_FAILED: '검증 불합격',
    UNAVAILABLE_INPUT_MISSING: '예보 입력 없음',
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
    SWING_BREAKOUT: '스윙 돌파',
    SWING_PULLBACK: '스윙 눌림',
    SCREENER_THEME_LEADER: '테마 주도주',
    SCREENER_SEPA_STAGE2: 'SEPA 2단계',
    SCREENER_SECTOR_ROTATION_LEADER: '섹터 순환 주도주',
    SCREENER_EARNINGS_SURPRISE_DRIFT: '실적 서프라이즈 추세',
    SWING_PULLBACK_BUY: '스윙 눌림 매수',
    EVENT_CONTINUATION: '이벤트 지속',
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
    IMMEDIATE: '즉시 진입',
    EVENT_GAP_FILL: '이벤트 갭 메우기',
    VALUE_PULLBACK_BUY: '가치 눌림 매수',
    S04_SWING_BREAKOUT: '스윙 돌파',
    S04_swing_breakout: '스윙 돌파',
    S03s_pullback_swing: '스윙 눌림',
    ACC_HIDDEN_GEM: 'ACC 꿀종목 적립',
  },
  style: {
    SWING: '스윙',
  },
  sectorFlag: {
    LEADING: '선도',
    LAGGING: '부진',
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
  // 러너 공시 규칙의 제목 분류(G12 — stock_strategy::disclosure CATEGORIES · 8-K 항목 · 합병 원인).
  disclosureCategory: {
    audit_rejection: '감사의견 거절 · 부적정 · 한정',
    embezzlement: '횡령 · 배임',
    delisting: '상장폐지 · 관리종목',
    bankruptcy: '부도 · 회생 · 파산',
    trading_halt: '거래정지',
    capital_reduction: '감자 · 주식병합',
    unfaithful_disclosure: '불성실공시',
    rights_issue: '유상증자',
    dilutive_bond: '전환사채 · 신주인수권',
    ownership_change: '대량보유 · 최대주주 변경',
    inquiry: '조회공시',
    litigation: '소송 · 가처분',
    major_contract: '단일판매 · 공급계약',
    material_agreement: '중요 계약 체결(8-K 1.01 · 기록만)',
    control_change: '지배권 변경(8-K 5.01 · 기록만)',
    treasury_acquire: '자기주식 취득',
    free_share: '무상증자',
    merger_halt: '합병 심사 중 거래정지',
    delisting_merger: '현금 합병 · 공개매수 상장폐지',
    corporate_action_cash_out: '현금 합병 — 상장폐지, 증권사 정산 대기',
    cash_merger_pending: '현금 합병 진행 중 — 진입 제외',
    corporate_action_unfollowed: '러너가 따를 수 없는 주식 전환',
    listing_notice_unjudged: '상장 통지(상폐 · 이전 미판별)',
    neutral: '해당 분류 없음',
    reversed: '정정 · 철회 · 해제',
  },
  // 그 분류에 걸린 러너 규칙(STRATEGY §5-1 A11 · §7-1 ⑤ · §7-1c).
  disclosureEffect: {
    BLOCKS_ENTRY: '신규 매수 차단',
    EXITS: '보유 청산',
    FREEZES: '불타기 동결',
    CATALYST: '촉매(기록)',
    WARNS: '경고(기록)',
    NONE: '규칙 효과 없음',
    EXCLUDED: '규칙 제외',
  },
  // 공시 문장 발견의 분류(8f 5435fed67 리포트 근거 `finding_category` — stockbot.analysis.filing_intelligence 의 규칙 범주 ·
  // 회사 문서 개정 · SEC 8-K 항목). `<범주>_resolved` 는 findingCategoryTerm 이 "— 해소 · 부정 문장"을 붙인다. 이 말의 표는 여기 하나.
  filingFindingCategory: {
    going_concern: '계속기업 불확실성',
    financial_restatement: '재무제표 재작성',
    internal_control: '내부통제 취약',
    auditor: '감사인',
    listing: '상장 유지',
    trading_status: '거래 정지 · 재개',
    dilution: '지분 희석',
    microcap_financing: '소형주 자금 조달',
    liquidity: '유동성',
    debt: '부채 · 약정',
    litigation: '소송',
    regulatory: '규제 · 인허가',
    clinical: '임상',
    contract: '계약',
    customer_concentration: '고객 집중',
    related_party: '특수관계자 거래',
    stock_compensation: '주식 보상',
    export_control: '수출 통제',
    patent: '특허',
    capacity: '생산 능력',
    backlog: '수주 잔고',
    inventory: '재고',
    operating_metrics: '영업 지표',
    credit_quality: '여신 건전성',
    capital_adequacy: '자본 적정성',
    reserves: '매장량 · 생산',
    corporate_document_restatement: '정관 · 회사 문서 개정',
    sec_8k_item: '8-K 공시 항목',
    sec_8k_unknown_item: '분류 표에 없는 8-K 항목',
  },
  calendarKind: {
    MACRO: '경제지표',
    EARNINGS: '실적',
  },
  /** 공시·기사 · 지표 발표의 입장 · 어조(생산자 분류 라벨의 코드 — FIX-1025 E13 화면 말). */
  stance: {
    POSITIVE: '긍정',
    NEGATIVE: '부정',
    NEUTRAL: '중립',
    MIXED: '엇갈림',
    HAWKISH: '매파적',
    DOVISH: '비둘기파적',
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
    BELOW_CONSENSUS: '예상 하회',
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
  epsReason: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
    // 시장 맥락 보드 상태(market_regime.compute_kr_flow_state — 외국인 순매수 수량 20일 z ±1).
    foreign_accum: '외국인 매집',
    foreign_distrib: '외국인 분산',
  },
  freshness: {
    fresh: '최신',
    recent: '최근',
    stale: '지연',
  },
  mode: {
    shadow: '모의투자',
    paper: '모의투자',
    live: '실거래',
    // 러너 heartbeat 의 실행 모드(ExecutionMode — 세대 10부터 모드 배지의 원천).
    REPLAY: '재현',
    SHADOW: '모의투자', // 러너 heartbeat 모드 이름은 아직 SHADOW — Shadow 계좌 퇴역(10-21) 뒤 주문은 KIS 모의계좌로 나간다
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
    // 뉴스 원천 이름(생산자 `source.name` 원문 — 2026-11-02 화면 점검: 영어 API 이름 대신 원천 이름).
    'Naver News Search': '네이버 뉴스',
    'Naver News Search API': '네이버 뉴스',
    yahoo: 'Yahoo Finance',
    EQUITY_PERPETUAL_PROXY: '주식 연동 무기한 선물',
    DEPOSITARY_RECEIPT: '예탁증서',
    HL_HIP3_PERP: '하이퍼리퀴드 무기한 선물',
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
    URGENT: '긴급',
    INFO: '참고',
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
  // ── §16 러너 원천(Rust 커널 어휘 — 골든 rust/stock-host/tests/fixtures/runtime/golden 과 커널 enum 에서) ──
  candidateState: {
    DISCOVERED: '발견',
    OBSERVING: '관찰',
    SCENARIO_READY: '셋업 준비',
    CLOSED: '종결',
  },
  // 러너 진입 상태 한 뜻(FIX-1021 B4 — 셋업 표 상태 열 · 서랍 · 레인이 같은 말): 대기 · 무장 · 발화 · 보유. 주문 대기는 발화 뒤 단계.
  entryState: {
    WATCH: '대기',
    ARMED: '무장',
    TRIGGERED: '발화',
    ORDER_PENDING: '발화 · 주문 대기',
    ACTIVE: '보유',
  },
  terminal: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  noTrade: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
  measureCause: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
    // T1.2 (FLOW-1018 §1-2, stock-data screen/setups.rs rule .8 — 2026-10-18).
    C7_FIB_618_RETRACE: '피보나치 0.618 되돌림 반등',
    C8_FVG_FILL: '공정가치 갭(FVG) 채우기',
    D4_TRENDLINE_SUPPORT: '상승 추세선 지지 반등',
    E5_EARLY_UPTREND_BOS: '상승 초입 — 성격 변화 뒤 첫 높은 저점, 구조 돌파',
    F4_ADVERSE_ABSORB_RECLAIM: '악재 소화 반등 — 품질 통과 회사의 악재 뒤 되찾기',
  },
  /** 셋업 진입 타이밍(STR-31 §4 — 짧은·긴 표기 모두). 러너가 어떻게 들어가는지를 한 문장으로. */
  setupTiming: {
    T1: '개장 범위 돌파(개장 5–30분 안)',
    T1_OPEN_RANGE: '개장 범위 돌파(개장 5–30분 안)',
    T2: '장중 진입선 돌파',
    T2_LINE_CROSS: '장중 진입선 돌파',
    T3: '종가 확인 뒤 다음 세션 진입',
    T3_CLOSE_CONFIRM: '종가 확인 뒤 다음 세션 진입',
    // 진입 방식의 이름(상태 아님) — '대기'를 붙이면 끝난 셋업에도 기다리는 것처럼 읽혔다(정민님 11-03 INTC).
    T4: '진입선 지정가로 진입',
    T4_LIMIT_AT_LINE: '진입선 지정가로 진입',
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
    S03S: '스윙 눌림 매수',
    S03s: '스윙 눌림 매수',
    S04: '스윙 돌파',
    S06: '스윙 추세 추종',
    S07: '이벤트 갭 메우기',
    S08: '이벤트 연속',
    S09: '가치 눌림 매수',
    S10: '와이코프 스프링',
    S04_SWING_BREAKOUT: '스윙 돌파',
    S04_SWING_RETEST: '스윙 리테스트',
    S03S_SWING_PULLBACK_BUY: '스윙 눌림 매수',
    S06_SWING_TREND_FOLLOW: '스윙 추세 추종',
    S09_VALUE_PULLBACK_BUY: '가치 눌림 매수',
    S10_WYCKOFF_SPRING: '와이코프 스프링',
    S07_EVENT_GAP_FILL: '이벤트 갭 메우기',
    S08_EVENT_CONTINUATION: '이벤트 연속',
    S12: '구조 눌림',
    S13: '상승 초입',
    S14: '악재 소화 반등',
    S12_STRUCTURE_PULLBACK: '구조 눌림',
    S13_EARLY_UPTREND: '상승 초입',
    S14_ADVERSE_ABSORB: '악재 소화 반등',
    S11: '장중 모멘텀',
    S11_INTRADAY_MOMENTUM: '장중 모멘텀',
    HUMAN_MANUAL: '사람 주문(수동 로트)',
  },
  /**
   * 셋업 상태(차트 겹침 — 체결 여부는 형성 뒤 5세션까지, 체결 뒤는 판정한 마지막 봉까지 — 서버 chart-setups.2026-11-03.1).
   * 버킷은 setupBucket, 러너 연결은 setupRunner, 끝난 까닭은 setupCause.
   */
  setupState: {
    READY: '성립 중 — 마지막 봉까지 셋업 유지',
    TRIGGERED: '체결 — 마지막 판정 뒤 5봉 안에 진입선 채워짐, 판정한 마지막 봉까지 손절선 닿음·무효선 아래 마감 없음',
    INVALIDATED: '무효 — 체결 전이든 뒤든 무효선 아래 마감 또는 손절선 닿음',
    EXPIRED: '만료 — 체결·무효 없이 셋업이 끝남',
  },
  /** 셋업이 끝난 까닭 · 상태를 판정하지 못한 까닭(서버 `state_cause`). */
  setupCause: {
    HARD_STOP_TOUCHED: '손절선 닿음',
    X_CLOSE_BROKEN: '무효선 아래 마감',
    NOT_HELD: '체결 없이 셋업 끝남',
    PRICE_BREAK_UNADJUSTED: '판정 뒤 가격 기준 단절',
    SESSION_GAP_OVER_20D: '판정 뒤 20일 넘는 거래 공백',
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
    ENTRY: '진입선',
    INVALIDATION: '무효선(종가 기준)',
    HARD_STOP: '손절선(장중 즉시)',
    MA: '이동평균',
    FIB: '피보나치 되돌림 레벨',
    BASE: '베이스',
    BOX: '박스',
    FLAG: '플래그',
    ZONE: '존',
    RANGE: '범위',
    GAP: '갭',
  },
  /** 러너 적격 표지(서버 우선순위 순, 첫째를 크게) — 차트 범례·툴팁의 문장. */
  setupEligibility: {
    PRICE_BREAK_OR_GAP_IN_WINDOW: '판정 창에 가격 단절 또는 20일 넘는 공백 — 레이크·러너 규칙상 판정하지 않는 창(옛 서버)',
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
  runnerGateNotJudged: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
  runnerLevelsBlank: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
    CHOCH: '성격 변화(CHoCH) — 종가로 넘은 직전 낮은 고점',
    EVENT_DAY: '악재 공시가 알려진 날',
  },
  /** 러너 관측(`ui.runtime_observations.v1` kind — 정합 4). */
  runnerObs: {
    UNIVERSE_EXCLUDED: '유니버스 제외',
    ADD_BLOCK: '추가 매수 차단',
    ESCALATION: '사람 확인 필요',
    FOCUS: '주목 구간',
    SKIPPED_DRAFT: '건너뛴 계획 초안',
    // 브로커 계좌(모의 · 실거래)의 계획 메모 · 신규 위험 준비 전(de B5 a0e2c16e6). 이름을 바꾸기 전에 적힌 행은 옛 종류
    // 그대로 최근 기록에만 보인다 — 그때는 모의 계좌만 이렇게 계획했다.
    ACCOUNT_NOTE: '계좌 메모',
    ACCOUNT_NOT_READY: '계좌 신규 위험 준비 전',
    PAPER_NOTE: '모의 계좌 메모',
    PAPER_NOT_READY: '모의 계좌 준비 전',
    UNOWNED_INTENT: '주인 없는 주문 사건',
    CANDIDATE_CLOSED: '후보 종결',
    WEAKENED: '셋업 약화',
    KR_LIQUIDITY_FLOOR: '국장 유동성 하한',
    KR_X1_FLOOR: '국장 X-1 하한',
    SESSION_INPUTS: '세션 입력',
    PRODUCER_REFUSAL: '생산자 거부',
    RECORDER: '기록기',
  },
  /** 러너 관측 행의 사유 코드(러너가 쓰는 원 코드 — 모르는 코드는 원문 그대로). */
  runnerObsCode: {
    NOT_READY: '판정 준비 전',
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
  gateNotPreviewed: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** 계획기 조건의 앞 코드(`plan.rs` 의 `CODE: …` — 코드 없는 문장은 원문만). */
  gateCondition: {
    SETUP_CAP_REACHED: '셋업 동시 보유 상한',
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
    STOCK_RUNTIME: '러너',
    STOCK_EXECD: '집행기',
    STOCK_EXECD_LIVE: '실거래 집행기',
    STOCK_SURFACE: '데스크 서버',
    STOCK_STREAM: '시세 수집기',
    STOCK_BROKER_VIEW: '증권사 조회기',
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
    SCENARIO_REVISION: '셋업 개정',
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
    // FLOW-1018 §1-7 '프로필'(T1) — 진입 자본 링크.
    setup_family: '셋업 계열',
    stock_grade: '종목 등급(스토리)',
    trade_profile: '관리 프로필',
    stock_grade_story_ppm: '종목 등급의 스토리 점수',
    ladder_waived_day_entry: '단타 진입 — 분할 사다리 없이 한 번에',
    // DESK-1101 I-4(P1-5) — 진입 자본 링크의 AI 최종 선정 표지(plan.rs `ai_selection_record`): 최종 후보 · 순위 · 확신, 관심 · 제외(새 진입 없음),
    // AI 판정이 없어 규칙대로 들어간 까닭(`ai_fallback_rule__<원인>`).
    ai_final: 'AI 최종 후보',
    ai_final_rank: 'AI 최종 후보 순위',
    ai_final_conf_high: 'AI 확신 높음',
    ai_final_conf_medium: 'AI 확신 중간',
    ai_final_conf_low: 'AI 확신 낮음',
    ai_not_final_watch: 'AI 관심 — 새 진입 없음',
    ai_not_final_reject: 'AI 제외 — 새 진입 없음',
    ai_fallback_rule__AI_NO_FILE: 'AI 검수 없음(이 세션 AI 선정 파일 없음) — 규칙대로',
    ai_fallback_rule__AI_NOT_REVIEWED: 'AI 검수 없음(이 셋업 검수 기록 없음) — 규칙대로',
    ai_fallback_rule__AI_TIMEOUT: 'AI 검수 없음(시간 초과) — 규칙대로',
    ai_fallback_rule__AI_CHECK_FAILED: 'AI 검수 없음(답이 검사를 통과하지 못함) — 규칙대로',
    ai_fallback_rule__AI_BUDGET_EXHAUSTED: 'AI 검수 없음(비용 한도) — 규칙대로',
    ai_fallback_rule__AI_REFUSED: 'AI 검수 없음(답 거절) — 규칙대로',
    ai_fallback_rule__AI_API_ERROR: 'AI 검수 없음(호출 오류) — 규칙대로',
    ai_fallback_rule__AI_NOT_CONFIGURED: 'AI 검수 없음(호출 설정 없음) — 규칙대로',
    ai_fallback_rule__AI_BUNDLE_FAILED: 'AI 검수 없음(자료 묶음 실패) — 규칙대로',
    // V6(T1.9) — 셋업 유형별 위험 · 섹터 역할 · 프로필 사다리.
    setup_risk_type: '셋업 위험 유형',
    setup_risk_base_ppm: '셋업 유형 기본 위험률',
    sector_role: '섹터 역할',
    sector_contenders: '같은 섹터 경쟁 후보 수',
    sector_rank_unknown: '섹터 역할 판정 못 함(위험 ×1.0)',
    sector_rank: '섹터 순위',
    ladder_profile_loss: '사다리 손절 때 잃는 금액(T-III 기본 × 등급)',
    ladder_profile_unit: '사다리 한 칸 금액',
    ladder_notional_capped: '사다리 금액 상한에 걸림',
    ladder_order_capped: '사다리 주문 상한에 걸림',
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
    // §9-3 X3(de U5e): 사람 주문 플레이북 진입의 무효선 — 러너 존 하단을 호가 단위에 맞춘 값(계좌 금액 자릿수).
    playbook_x: '플레이북 무효선 X',
    // 사람의 추가 매수(de f29b8c378): 그 PM 링크가 남긴 수량과 로트의 위험 예산(1R) 전 · 후.
    human_add_qty: '사람 추가 매수 수량',
    risk_budget_from: '위험 예산(추가 전 1R)',
    risk_budget_to: '위험 예산(추가 뒤 1R)',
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
  zoneAdd: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** §15 존 기계가 행동 없이 기록만 한 사건(러너 manage.rs `noted`, de A5). */
  zoneNoted: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** 결정 링크의 표지(값이 아닌 상태 — label 접미사 _not_ready·_unobserved·_absent). */
  tapeState: {
    NOT_READY: '입력 준비 안 됨',
    UNOBSERVED: '관측 못 함',
    ABSENT: '값 없음',
  },
  /** 값 없음 표지의 사유(label `<대상>_absent_<사유>` — 러너 plan.rs SUPPORTS_*). */
  tapeReason: {
    UNREADABLE: '현재가 아래 레벨을 읽지 못함',
    STORY_COVERAGE_LOW: '스토리 항목을 아는 비율이 낮음',
    NOT_RANKED: '탐침이 순위를 매기지 않음(실제 판정에서만 통과)',
    JUDGED_ALONE: '혼자 판정 — 겨룰 후보 없음',
    SECTOR_UNKNOWN: '섹터 분류 없음',
    RS_NOT_FINITE: '상대강도가 유한한 수가 아님',
    PEER_RS_UNKNOWN: '같은 섹터 후보의 상대강도를 모아 볼 수 없음',
    STORY_NO_KNOWN_ITEM: '아는 스토리 항목 없음',
    STORY_NOT_SUPPLIED: '스토리 입력을 받지 않음',
    STORY_RUN_STALE: '스토리 계산 회차가 오래됨',
    HUMAN_LOT: '사람이 연 로트',
  },
  /** 원핫 label 의 범주(러너 plan.rs 사이징 regime_<상태> · manage.rs 플레이북 손절 상향 pm_reason_<코드>). */
  tapeCategory: {
    // 5a 섹터 행 기준(sector_rows_basis_<index|members>) — 섹터 지수 id(sector_index_<id>)는 id 그대로 보인다.
    INDEX: '섹터 지수',
    MEMBERS: '구성 종목 합성',
    // 포지션 규칙(stock-position `Rule`)의 손절 상향 사유 — 포트폴리오 '손절 상향' 칸(last_raise.code, O-29 11-04).
    STRUCTURE_BREAKEVEN: '구조 상향 — 확정된 스윙 저점 아래로 손절 상향',
    BREAKEVEN_ARM: '본절 무장 — 손절을 본절(평단 + 왕복 비용)로',
    RUNNER_TRAIL: '추세 트레일 — 남은 물량 손절 상향',
    TAKE_PROFIT_1: '1차 익절 — 나머지 손절을 본절로',
    TAKE_PROFIT_2: '2차 익절 — 트레일 시작',
    BULL: '상승',
    SIDEWAYS: '횡보',
    BEAR: '하락',
    PM_BREAKEVEN_1R: '1R 도달 — 본절(왕복 비용 포함)',
    PM_BREAKEVEN: '본절(왕복 비용 포함)',
    PM_BREAKEVEN_SUPPORT_CONFIRMED: '지지 확인 — 지킬 존 하단 아래로 손절 상향(평단 + 왕복 비용 이상, 진짜 본절)',
    PM_STRUCTURE_SUPPORT_CONFIRMED: '지지 확인 — 지킬 존 하단 아래로 손절 상향(아직 본절 아래, 구조 상향)',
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
    PM_MOM_DAY_LOW: '모멘텀 보유분 — 그날 저가로 손절 상향',
    PM_OVERHEAT_TIGHTEN: '과열 조임 — TP1 뒤 과열(종가 > EMA20 + 3 ATR 또는 넓은 양봉 셋)이라 손절을 직전 일봉 저가·장중 확정 저점 아래로',
    // FLOW-1018 §1-7 '프로필'(T1 10-18) — 단타 · 스윙의 손절 올림 사유.
    PM_BREAKEVEN_DAY_STRUCTURE: '단타 빠른 본절 — 트레일 봉의 확정 저점이 평단 + 왕복 비용 위라 손절을 그 선으로',
    PM_BREAKEVEN_DAY_SURGE: '단타 급등 본절 — 손절을 평단 + 왕복 비용으로',
    PM_SWING_LOW_D1: '스윙 일봉 트레일 — 확정된 일봉 높은 저점 아래로 손절 상향',
    PM_BAND_BREAKOUT_FLOOR: '스윙 강한 저항대 돌파 확인 — 손절을 띠 바로 아래로',
    PM_TP1_LINE_SET: 'TP1 닿음(단타) — 로트 전체 손절을 TP1 바로 아래로(그 아래로 오면 전량 익절)',
    PM_DAY_CLIMAX_TIGHTEN: '단타 장중 과열 봉 — 손절을 그 봉 저점으로',
    // 진입 자본 링크의 위험 유형 · 섹터 역할(V6 — setup_risk_type_<t_i|t_ii|t_iii> · sector_role_<leader|follower>).
    T_I: 'T-I 즉시 진입',
    T_II: 'T-II 지정가 한 번',
    T_III: 'T-III 분할 모아가기',
    LEADER: '섹터 선도(위험 ×1.0)',
    FOLLOWER: '섹터 추종(위험 ×0.5)',
    // 진입 자본 링크의 프로필 표지(setup_family_<계열> · stock_grade_<등급> · trade_profile_<프로필>).
    BREAKOUT: '돌파',
    PULLBACK: '눌림',
    ACCUMULATION: '매집',
    ADVERSE_ABSORB: '악재 소화',
    S: 'S',
    A: 'A',
    B: 'B',
    C: 'C',
    DAY: '단타',
    SWING: '스윙',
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
    SHADOW_REPLAY: '러너 기록',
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
    SHADOW: '모의투자', // 러너 모드 이름은 아직 SHADOW — Shadow 계좌 퇴역(10-21) 뒤 주문은 KIS 모의계좌로(mode 표와 같은 말)
    PAPER: '모의투자',
    LIVE_DRY_RUN: '실전 모의',
    LIMITED_LIVE: '제한 실거래',
    PRODUCTION_LIVE: '실거래',
  },
  /** U5 갈래의 끝 — 청산 사유(§7-1 규칙) · 미진입 사유 · 중단(censored) 사유. 후보 종결 사유는 원 코드로 온다. */
  entryArmReason: {
    STOP_TOO_WIDE: '손절 폭 8% 초과 — 진입 안 함',
    HORIZON_EXPIRED: '기간 만료 — 러너 미진입',
    THESIS_INVALIDATED: '논지 무효 — 러너 미진입',
  },
  /** U5 갈래의 진입 출처. */
  entryBasis: {
    NEXT_SESSION_OPEN: '다음 세션 시가 1R',
    NEXT_SESSION_OPEN_THIRD: '다음 세션 시가 1/3R(러너 스타터 없음)',
    RUNNER_FILLS: '러너 실제 체결',
    RUNNER_STARTER_FILLS: '러너 스타터 체결만',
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
  /** 토스 주문 상태(`OrderStatus`) — 계좌 페이지의 주문 원장 · 실거래 장부의 토스 쪽. */
  tossOrder: {
    FILLED: '체결',
    CANCELED: '취소',
    OPEN: '미체결',
    PENDING: '체결 대기',
    PARTIAL_FILLED: '부분 체결',
    PENDING_CANCEL: '취소 대기',
    PENDING_REPLACE: '정정 대기',
    REJECTED: '거부',
    CANCEL_REJECTED: '취소 거부',
    REPLACE_REJECTED: '정정 거부',
    REPLACED: '정정됨',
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
    RUST: '러너가 매매 권한 보유 — 옛 매매 경로 막힘',
    PYTHON_LEGACY: '옛 매매 경로가 권한 보유 — 러너 전환 전',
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
    scenario: '셋업',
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
    REVERSAL_CONFIRMED: '반전 캔들 확정',
    OVERHEAD_NOT_HEAVY: '위 매물 무겁지 않음',
    UPSIDE_ROOM: '상한가까지 여유',
    UPSIDE_ROOM_NEAR_OK: '상한가까지 여유(근접 포함)',
    RS_LEADER_OR_SUPPLY_ACCEL: '상대강도 주도·수급 가속',
    PRICE_IGNITION: '가격 점화(강한 종가·거래대금 급증)',
    THEME_LEADER_CANDIDATE: '테마 주도 후보',
    TURNOVER_FLOOR: '거래대금 하한',
    NOT_LIMIT_UP_NEAR: '상한가 근접 아님',
    LIMIT_UP_PROXIMITY: '상한가 근접·중간',
    MCAP_CAP: '시가총액 상한 이하',
  },
  /** 검색식 하나의 답(stock_data::screen::screeners::ScreenerVerdict) — 탈락이면 관문은 사전 `gate`. */
  screenerVerdict: {
    MATCH: '통과',
    DIED_AT: '탈락',
    UNDECIDED: '판정 못 함',
  },
  /** 발견 태그 행의 상태(stock_strategy::candidate_tags::TagStatus) — 태그가 없는 두 상태는 서버 `why` 가 까닭. */
  tagStatus: {
    TAGGED: '발견 세션 화면으로 기록',
    SESSION_PASSED: '다음 세션이 먼저 와 기록 안 함',
    NO_SCREEN: '화면 없음',
  },
  /** 발견 태그의 측정 가족(stock_strategy::candidate_tags::family_of — 레지스트리 가족). */
  tagFamily: {
    trend_template: '추세 템플릿',
    trend_state: '추세 상태',
    momentum: '모멘텀·주도',
    chart_pattern: '차트 패턴',
    breakout_volume: '돌파·거래량',
    reversal_candle: '반전 캔들',
    overhead_supply: '위 매물',
    limit_up: '상한가 거리',
    momentum_pullback: '급등 뒤 눌림',
    close_strength: '종가 강도',
    level_confluence: '지지 합류',
    short_flow: '공매도 흐름',
    screener: '검색식',
    candidate_type: '후보 유형',
    grade_axis: '등급 축',
    family: '가격 행동 유형',
    scan_setup: '검색식 셋업',
    scan_setup_shaped: '셋업 진입권',
    select_quality: '선정 품질',
    supply_flow: '수급',
    fundamentals: '재무',
    d3_filter: '하락추세 지지선 셋업 거름',
    unregistered: '등록 안 된 태그',
  },
  /** §3-3 등급 축 하나가 적중도 빗나감도 아닌 까닭(stock_strategy::candidate_grade::AxisOutcome). */
  axisOutcome: {
    HIT: '적중',
    MISS: '빗나감',
    LEGACY_MISSING: '측정할 값 없음',
    UNDECIDED: '판정 못 함',
  },
  /** 러너 화면의 횡단면 판독 상태(RsReading · FactorReading · SectorReading · ZoneReading 의 state). */
  screenReading: {
    RATED: '순위 매김',
    UNRATED: '순위 밖',
    UNRANKED: '순위 밖',
    NO_MAP: '횡단면 없음',
    UNDECIDED: '판정 못 함',
    NOT_PRODUCED: '이 시장에 층 없음',
    DECIDED: '판정됨',
  },
  /** 상대강도 횡단면이 순위를 못 매긴 까닭(stock_data::screen::rs_rating::RsMapMiss). */
  rsMiss: {
    TOO_FEW_SYMBOLS: '채점된 종목이 너무 적음',
    ZERO_DISPERSION: '점수가 모두 같음',
    POOL_INPUT_MISSING: '시가총액 하한 입력 없음 — 종목 풀을 만들 수 없음',
  },
  // §16 러너 후보 깔때기(ui.runtime_auto.v1 funnel.stages[].stage) — 2026-09-29.
  runnerFunnel: {
    CANDIDATES: '열린 후보',
    SCENARIO_READY: '셋업 준비',
    ARMED: '진입 조건 대기 이후',
    TRIGGERED: '진입 신호 이후',
    ORDERS_WAITING: '주문 대기',
    ORDERS_TODAY: '오늘 주문',
    FILLS_TODAY: '오늘 체결',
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
    // 축 백분위의 축 이름(stockbot/shared/contracts/core_screen.py AXIS_* · US_AXIS_*) — 회사순위 근거 상세.
    earnings_yield: '이익수익률(E/P)',
    sales_yield: '매출수익률(S/P)',
    book_to_price: '주가순자산 역수(B/P)',
    roe_pct: '자기자본이익률(ROE)',
    operating_yield: '영업이익수익률(OP/P)',
    momentum_12_7: '12-7개월 모멘텀',
    earnings_yield_ttm: '최근 4분기 이익수익률(E/P)',
    gross_profit_to_assets: '총자산 대비 매출총이익(GP/A)',
    operating_cash_flow_to_assets: '총자산 대비 영업현금흐름',
    momentum_12_1: '12-1개월 모멘텀',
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
    SETUP_C5_H2_PULLBACK_T5_SHAPED: '셋업 진입권 · 일봉 H2 눌림(신호봉 고가 매수 스톱)',
    SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4: '셋업 발화 · 하락추세 지지선 분할 매수(진입선 지정가)',
    SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4_SHAPED: '셋업 진입권 · 하락추세 지지선 분할 매수(진입선 지정가)',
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
    // 뒤에 더한 네 셋업(stock-data screen/setups.rs SETUPS — 셋업 이름은 위 setup 사전과 같은 말).
    SETUP_C7_FIB_618_RETRACE_T4: '셋업 발화 · 피보나치 0.618 되돌림 반등(진입선 지정가)',
    SETUP_C7_FIB_618_RETRACE_T4_SHAPED: '셋업 진입권 · 피보나치 0.618 되돌림 반등(진입선 지정가)',
    SETUP_C8_FVG_FILL_T4: '셋업 발화 · 공정가치 갭(FVG) 채우기(진입선 지정가)',
    SETUP_C8_FVG_FILL_T4_SHAPED: '셋업 진입권 · 공정가치 갭(FVG) 채우기(진입선 지정가)',
    SETUP_D4_TRENDLINE_SUPPORT_T4: '셋업 발화 · 상승 추세선 지지 반등(진입선 지정가)',
    SETUP_D4_TRENDLINE_SUPPORT_T4_SHAPED: '셋업 진입권 · 상승 추세선 지지 반등(진입선 지정가)',
    SETUP_E5_EARLY_UPTREND_BOS_T2: '셋업 발화 · 상승 초입 구조 돌파(장중 진입선 돌파)',
    SETUP_E5_EARLY_UPTREND_BOS_T2_SHAPED: '셋업 진입권 · 상승 초입 구조 돌파(장중 진입선 돌파)',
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
    // D3 거름(PREREGISTRATION — 3년 낙폭 −54.3% 이하 또는 연간 영업손실, 관측 전용 가중 0 · SB-16).
    D3_FILTER_JUDGED: '하락추세 지지선 거름 판정됨',
    D3_FILTER_HIT: '하락추세 지지선 거름 해당',
    D3_FILTER_DD756_DEEP: '3년 낙폭 −54.3% 이하',
    D3_FILTER_OPERATING_LOSS: '연간 영업손실',
    // §5-2 스타터 원천 표지(candidate_grade source_tags) · 지지 합류를 판정 못 했을 때의 표지.
    HIDDEN_GEM: '꿀종목(등급 A)',
    LEVEL_CONFLUENCE_: '지지 레벨 합류',
  },
  /**
   * G13 판단 층 원자(술어) — `strategies/judge/catalogue.toml` 의 술어 279개 전부(판단 층 설계 §5-0 · 술어 표
   * docs/research/2026-10-14-feature-predicates.md). 마지막 결정의 까닭 · 기다리는 것의 막는 원자를 말로. 새 술어가 생기면 여기도
   * (judge.test.ts 가 표와 대조).
   */
  judgeAtom: {
    adverse_disclosure: '보유 뒤 청산 사유 공시',
    deadline_passed: '보호 기한 지남',
    price_le_stop: '현재가 ≤ 손절',
    price_le_stop_raw: '원 체결가 ≤ 손절',
    mark_actionable: '현재가로 행동 가능',
    pm_no_positive_r: '결정가에서 양의 R 없음',
    price_suspected: '결정가에 자본 변동 의심',
    breakout_failed_d1: '돌파 실패 확정 — 돌파 뒤 일봉 종가가 피벗 − 진입 ATR 절반 아래',
    bar_judgeable: '판단할 수 있는 봉',
    failed_breakout_applies: '돌파 실패 규칙 적용 대상',
    playbook_lot: '플레이북 관리 로트',
    x_focus: '무효선 X 주시',
    x_known: '무효선 X 기록됨',
    below_streak_ge_confirm: 'X 아래 연속 일수 ≥ 확인 일수',
    rvol_session_ge_anticipatory_min: '세션 상대 거래량 ≥ 선제 손절 하한',
    in_close_judgement_span: '종가 판정 구간 안',
    close_window_print_actionable: '종가 구간 체결로 행동 가능',
    x_confirmed: 'X 이탈 확인됨',
    close_window_print_lt_avg: '종가 구간 체결 < 평단',
    x_judged_today: '오늘 X 판정함',
    x_judged_once_a_day: 'X 를 하루 한 번 판정하는 시장',
    human_protect_full: '사람의 전량 보호 매도',
    human_protect_partial: '사람의 일부 보호 매도',
    x_close_to_record: '판정한 체결의 일봉 종가 기록 대기',
    x_settled_close_holds: '판정한 날 일봉 종가가 확정되어 무효선 × (1 − 여유) 이상 — 걸어 둔 종가 이탈 청산을 푼다',
    x_exit_sold_part: '종가 이탈 청산 매도가 이미 한 주 이상 팔림 — 판정 유지',
    ext_low_present: '연장 세션 저가 있음',
    atr_at_entry_known: '진입 때 ATR 알려짐',
    ext_session_known: '연장 세션 알려짐',
    ext_low_before_rebase: '연장 세션 저가가 자본 변동 전',
    ext_low_lt_stop_less_buffer: '연장 세션 저가 < 손절 − 여유',
    account_orders_session: '계좌가 이 연장 세션에 주문 가능',
    accumulate_lot: '손절 없는 모으기 로트',
    reverse_signal_fires: '반대 신호 청산 발동',
    structure_raise_ready: '구조 손절 올림 준비됨',
    pyramid_enabled: '불타기 켜짐',
    sleeve_swing: '스윙 슬리브',
    adds_lt_max: '추가 횟수 < 사다리 최대',
    adds_lt_pb_max: '추가 횟수 < 플레이북 최대',
    stop_ge_avg: '손절 ≥ 평단',
    new_high_close_and_mark: '일봉 종가 · 현재가 모두 직전 고점 위',
    overheat_known: '과열선 계산 가능',
    overheat_clear: '일봉 종가 ≤ 과열선',
    add_qty_ge_1: '추가 수량 1주 이상',
    projected_stop_lt_mark: '추가 뒤 손절 < 현재가',
    pb_risk_defined: '평단 아래 고정 손절 H 있음',
    // T1.6 지지 확인 본절(FLOW-1018 §1-6, 2026-10-18 — 옛 'MFE 1R → 본절' 무장 원자 pb_breakeven_armed 는 삭제됨).
    protected_zone_frozen: '지킬 존 잡힘(아직 쓰지 않음)',
    m5_reclaim_protected: '5분봉이 지킬 존을 되찾음(잡은 뒤)',
    trigger_close_gt_zone_hi: '발동 종가가 지킬 존 상단 위',
    zone_raise_gt_stop: '지지 확인 손절 수준이 지금 손절보다 위',
    true_breakeven_done: '진짜 본절 완료 — 손절이 평단 + 왕복 비용 이상',
    pm_variant_mom: '모멘텀 관리 방식(PM-MOM, 본절을 기다리지 않는 3분봉 트레일)',
    pb_switched: '플레이북 이평 손절로 전환',
    switch_ma_known: '전환 이평 계산 가능',
    legs_done: '사다리 다리 모두 끝남',
    legs_filled: '사다리 다리 모두 체결',
    trail_swing_low_known: '추적 스윙 저점 알려짐',
    mom_after_first_session: '모멘텀 첫 세션 뒤',
    mom_day_low_known: '모멘텀 첫 세션 저점 기록됨',
    pb_add_pullback_high_break: '추가 방식 = 눌림 고점 돌파',
    pb_add_new_high_on_volume: '추가 방식 = 거래량 동반 신고가',
    pb_add_breakout_pullback_reclaim: '추가 방식 = 돌파 눌림 회복',
    rvol_session_ge_min: '세션 상대 거래량 ≥ 추가 하한',
    pullback_high_broken: '눌림 고점 돌파',
    new_high_close: '체결 뒤 신고가 종가',
    brk_pb_reclaim_ready: '돌파 눌림 회복 판정 준비됨',
    brk_pb_reclaim: '돌파 눌림 회복 확인',
    zone_init_ready: '띠 기계 시작 조건(X · 초기 손절)',
    m15_fresh: '새 15분봉 완성',
    m15_close_gt_band_hi: '15분봉 종가 > 띠 위',
    m15_close_lt_band_lo_less_buffer: '15분봉 종가 < 띠 아래 − 여유',
    band_present: '체결 뒤 저항 띠 있음',
    band_is_support: '띠가 돌파한 지지 띠',
    band_strength_ge_tp_min: '띠 강도 ≥ 익절 최소',
    approach: '띠에 다가옴',
    band_touched: '띠에 닿음',
    touched_now: '이번 봉에서 띠에 닿음',
    close_gt_avg: '종가 > 평단',
    machine_started: '띠 기계 시작됨',
    sell_working: '매도 주문 걸려 있음',
    human_sell_resting: '사람의 매도가 걸려 있음',
    protection_overdue: '보호 기한 10초 넘게 지남',
    zone_watching: '저항 띠 주시 중',
    support_awaiting_retest: '돌파한 띠 재시험 대기',
    m5_reclaim_band: '5분봉 띠 회복 확인',
    adds_taken_since_pending: '대기 뒤 추가 매수 있음',
    close_gt_support_band_lo: '종가 > 지지 띠 아래',
    invalid_ready: '무효화 판정 준비됨',
    legs_open: '열린 사다리 다리 있음',
    entry_bar_low_to_freeze: '진입 봉 저가 기록 대기',
    gap_mid_to_freeze: '갭 중간값 기록 대기',
    invalid_brk_b2_applies: '돌파 3일 무효화 적용 대상',
    invalid_brk_b2_condition: '돌파 뒤 3일 안에 피벗 아래 종가',
    invalid_brk_b2_taken: '돌파 3일 무효화 이미 처리',
    invalid_brkpb_p2_applies: '돌파 눌림 거래량 무효화 적용 대상',
    invalid_brkpb_p2_condition: '돌파 눌림 거래량 비율 > 1.5',
    invalid_brkpb_p2_taken: '돌파 눌림 거래량 무효화 이미 처리',
    invalid_ret_p2_applies: '되돌림 거래량 무효화 적용 대상',
    invalid_ret_p2_condition: '되돌림 눌림 거래량 비율 > 1.5',
    invalid_ret_p2_taken: '되돌림 거래량 무효화 이미 처리',
    invalid_ret_p3_applies: '되돌림 15분 종가 무효화 적용 대상',
    invalid_ret_p3_condition: '15분봉 종가 두 번 연속 기준선 − 여유 아래',
    invalid_ret_p3_taken: '되돌림 15분 종가 무효화 이미 처리',
    invalid_pull_l1_applies: '눌림 저점 하락 무효화 적용 대상',
    invalid_pull_l1_condition: '체결 뒤 일봉 저점이 낮아지고 종가 < 50일선',
    invalid_pull_l1_taken: '눌림 저점 하락 무효화 이미 처리',
    invalid_pull_l2_applies: '눌림 깊이 무효화 적용 대상',
    invalid_pull_l2_condition: '일봉 종가가 눌림 구간 고점보다 3 ATR 넘게 아래',
    invalid_pull_l2_taken: '눌림 깊이 무효화 이미 처리',
    invalid_rev_r2_applies: '반전 무효화 적용 대상',
    invalid_rev_r2_condition: '체결 뒤 일봉 3개가 기준선 E 위로 마감 못 함',
    invalid_rev_r2_taken: '반전 무효화 이미 처리',
    invalid_mom_m2_applies: '모멘텀 VWAP 무효화 적용 대상',
    invalid_mom_m2_condition: '15분봉 종가 < 세션 VWAP',
    invalid_mom_m2_taken: '모멘텀 VWAP 무효화 이미 처리',
    invalid_evt_e2_applies: '이벤트 갭 무효화 적용 대상',
    invalid_evt_e2_condition: '체결 뒤 일봉 종가 < 갭 중간값',
    invalid_evt_e2_taken: '이벤트 갭 무효화 이미 처리',
    rung_is_leg: '사다리 다리',
    rung_is_main: '본진입 다리',
    rung_is_pyramid: '불타기 다리',
    rung_is_persons_add: '사람의 추가 매수 다리',
    rung_is_entry: '로트의 진입 주문',
    lot_terminal: '로트 끝남',
    lot_exiting_or_terminal: '로트 청산 중이거나 끝남',
    lot_open_or_reducing: '로트 열림 · 줄이는 중',
    lot_holds_shares: '로트에 주식 있음',
    unknown_recovery: '로트 결과 확인 중',
    contradicted: '장부와 증권사가 어긋남',
    mark_before_rebase: '체결가가 자본 변동 전 기준',
    x_exit_decided: '무효선 청산 결정됨',
    ca_suspect_active: '이번 세션 가격에 자본 변동 의심',
    ladder_lot: '사다리 계획 로트',
    profile_lot: '사다리 프로필 로트',
    held_entry_withdrawal: '보유 없는 진입 주문 회수 대상',
    entry_is_live: '진입 주문 살아 있음',
    x_model: '패키지에 무효화 모델 있음',
    leg_partially_filled: '다리가 일부만 체결되고 끝남',
    leg_partial_noted: '다리 일부 체결 기록함',
    rearm_allowed: '다리 다시 걸기 허용',
    rung_rearmable: '다리를 다시 걸 수 있음',
    first_planned_leg: '첫 계획 다리',
    warn_freeze: '경고 공시로 새 다리 동결',
    add_window_open: '추가 매수 시간 창 열림',
    order_limit_gt_e: '진입선 위로 건 추격 주문',
    price_gt_order_limit: '현재가 > 그 주문의 지정가',
    open_check_due: '장 시작 5분 전 ~ 시작 (갭다운 확인 시간)',
    open_x_known: '무효화선 있음',
    open_estimate_fresh: '예상 시가 최신',
    open_estimate_le_x: '예상 시가 ≤ 무효화선',
    open_check_noted: '예상 시가 없음 오늘 기록함',
    kill_engaged: '킬 걸림',
    scenario_invalidated: '셋업이 무효로 닫힘',
    mark_le_avg: '현재가 ≤ 평단',
    price_le_leg_level: '현재가 ≤ 다리 발동가',
    price_gt_ladder_floor: '현재가 > 사다리 하한',
    within_arming_band: '다리 무장 띠 안',
    leg_trigger_le_stop: '다리 발동가 ≤ 손절',
    class_protective: '요청 = 보호 전량 매도',
    class_discretionary: '요청 = 재량 시장가 매도',
    class_reduce: '요청 = 지정가 축소',
    class_raise: '요청 = 손절 올림',
    class_add: '요청 = 보유 로트에 새 위험',
    class_pyramid: '요청 = 불타기 추가',
    class_entry: '요청 = 신규 진입',
    class_starter: '요청 = 스타터',
    request_extended: '연장 세션 이탈 대응 요청',
    request_binds_exit: '이미 청산 중인 로트에 묶인 사람 명령',
    unknown_buy: '결과를 모르는 매수 있음',
    manage_window: '관리 시간 창 열림',
    matching_window: '체결될 수 있는 시간',
    session_regular: '정규장',
    session_known: '세션 판정 있음',
    ext_order_window: '연장 세션 주문 창 열림',
    request_stop_breach: '체결가 손절 이탈 대응 요청',
    decision_data_actionable: '판단에 쓴 봉 · 체결로 행동 가능',
    sell_ceiling_zero: '팔 수 있는 수량 0',
    draining: '종료 절차 중(보호 청산만)',
    account_frames_held: '계좌 주문 송신 막힘',
    new_risk_blocked: '신규 위험 막힘',
    lot_kill_engaged: '로트 킬 걸림',
    kill_scope_engaged: '범위 킬 걸림',
    capital_policy_unsupported: '지원하지 않는 자본 정책',
    risk_budget_unsupported: '지원하지 않는 위험 예산',
    accumulation_plan_unsupported: '지원하지 않는 모으기 계획',
    facts_missing: '종목 시장 사실 없음',
    facts_market_mismatch: '시장 사실이 다른 시장 것',
    facts_scale_mismatch: '셋업 가격 · 거래대금 척도 불일치',
    facts_adv_negative: '평균 거래대금이 음수',
    refused_today: '오늘 이미 거부됨',
    draft_stale: '진입 초안이 낡음',
    draft_already_ordered: '초안 주문이 이미 나감',
    draft_expired: '초안의 셋업 만료',
    intent_registered: '초안 주문이 이미 등록됨',
    starter_stale: '스타터 초안이 낡음',
    in_starter_band: '스타터 가격 띠 안',
    entry_hold_window_open: '진입 보류 30초 창 안',
    instrument_held: '계좌가 이 종목 보유',
    instrument_working: '이 종목 매수 주문 걸려 있음',
    risk_sizing: '위험 기준 수량 계산',
    scenario_has_stop: '셋업에 손절가 있음',
    disclosure_blocked: '진입 차단 공시(90일 안)',
    disclosure_unknown: '공시 차단 창을 판정하지 못함(공시 스냅샷 없음 · 비상장 · 피드 기간 부족)',
    paper_not_tradable: '모의 계좌 거래 목록에 없음',
    ca_unresolved: '보유 로트 자본 변동 미해결',
    replay_mode: '재생 모드',
    unquoted_adds: '호가 없이 추가 허용',
    reissue_backoff_holds: '보호 재발행 대기 중',
    add_live: '추가 매수 주문 살아 있음',
    add_limit_off_scale: '추가 지정가 척도 어긋남',
    pyramid_size_liquidity: '불타기 수량 — 거래대금 1% 제한에 1주 미만',
    pyramid_size_notional_cap: '불타기 수량 — 금액 상한에 1주 미만',
    pyramid_sizing_refused: '불타기 수량 계산 거부',
    pyramid_cash_short: '불타기 현금 부족',
    plan_rungs_open: '계획 다리 살아 있음',
    entry_size_safety_deny: '진입 수량 — 안전 거부',
    entry_size_capital_deny: '진입 수량 — 자본 거부',
    entry_size_liquidity_deny: '진입 수량 — 유동성 거부',
    entry_size_data_not_ready: '진입 수량 — 자료 준비 전',
    ledger_lt_qty: '로트 수량 > 원장',
    ledger_le_zero: '원장이 팔 수 있게 한 수량 0',
    reduce_qty_gt_ledger: '축소 수량 > 원장',
    truth_fresh: '증권사 대조 일치 · 유효',
    truth_hold_cause: '증권사 대조 보류 사유(만료 · 없음 · 복구 중)',
    truth_lapsed: '증권사 대조 만료',
    truth_missing: '증권사 대조 없음',
    truth_diverged: '증권사 대조 어긋남',
    truth_recovering: '증권사 대조 복구 중',
    truth_unreadable: '증권사 대조를 읽지 못함',
    quote_usable: '호가 쓸 수 있음',
    quote_present: '호가 기록 있음',
    quote_absent: '호가 없음',
    quote_ahead: '호가가 판단 시각보다 앞섬',
    quote_stale: '호가 오래됨',
    quote_unhealthy: '호가 품질 나쁨',
    quote_hold_cause: '호가 보류 사유(없음 · 오래됨 · 품질)',
    vi_active: '변동성 완화 장치 발동 중',
    vi_recent: '변동성 완화 장치 해제 60초 안',
    vi_clear: '변동성 완화 장치 없음',
    vi_unknown: '변동성 완화 장치 상태를 확인하지 못함(원천 없음 · 관측 없음 · 낡음 · 읽기 실패)',
    designation_blocked: '거래소 강한 지정(진입 차단)',
    designation_unknown: '종목 지정 상태를 판정하지 못함(관측을 읽지 못함 · 원천 없음 · 세션 시작 뒤 응답 없음)',
    designation_unobserved: '종목 지정 관측 없음',
    vi_unobserved: '변동성 완화 장치 관측 없음',
    market_fresh: '시장 사건이 최근',
    entry_required_ready: '패키지 필요 능력 준비됨',
    entry_invalidate: '진입 무효 조건',
    entry_can_arm: '진입 무장 조건',
    entry_can_trigger: '진입 발동 조건',
    entry_fire_held: '발동했지만 진입 보류가 붙듦',
    entry_chase_exceeded: '추격 한도 넘음',
    entry_family_mismatch: '패키지가 허용하지 않는 계열',
    entry_family_unresolved: '계열 미정 — 패키지가 허용하지 않음',
    revisable_setup: '고칠 수 있는 셋업',
    first_revision: '셋업 첫 판',
    has_support: '지지 셋업',
    pair_brk: '돌파 짝 셋업',
    structure_floor_known: '셋업 구조 하한 X 알려짐',
    after_breakout_now: '지금 돌파 뒤 상태',
    after_breakout_at_ready: '준비 시각 기준 돌파 뒤 상태',
    x_close_broken_since_ready: '준비 뒤 일봉 종가가 X 이탈',
    brkpb_revision_ok: '돌파 눌림 셋업으로 고칠 수 있음',
    brkpb_revision_refused: '돌파 눌림 고치기 거부',
    next_support_found: '다음 지지 띠 찾음',
    next_support_refused: '다음 지지 찾기 거부',
    d1_basis_restated: '셋업이 선 일봉이 뒤에 다시 확정됨',
    basis_rebuild_ok: '확정 일봉으로 다시 세운 셋업이 다름',
    basis_rebuild_refused: '확정 일봉으로 다시 세우니 구조 잃음',
    trigger_bar_own: '발동 봉이 최신 완성 봉',
    trigger_break_first: '발동선 아래 첫 종가',
    signal_live: '규칙이 세는 살아 있는 신호',
    signal_recordable: '새 후보로 기록할 수 있음',
    package_stepping: '패키지가 진입 단계 진행',
    intraday_scope: '15분 셋업 범위',
    intraday_superseded_by_d1: '일봉 판정이 15분 후보를 대신함',
    intraday_session_ended: '15분 후보의 세션 끝남',
    entry_open_for_expiry: '진입이 대기 · 무장 · 발동 상태',
    scenario_expired: '셋업 만료',
    entry_triggered: '진입 발동됨',
    trigger_unregistered: '발동 초안 주문이 등록되지 않음',
    entry_score_coverage_low: '진입 점수 근거 부족',
    entry_score_below_threshold: '진입 점수 기준 미달',
    compose_attach: '합치기 결과 = 붙임',
    compose_structure_lost: '합치기 결과 = 구조 잃음',
    compose_superseded: '합치기 결과 = 대체됨',
    compose_expired: '합치기 결과 = 기한 만료',
    trigger_planned_same_instrument: '같은 종목 발동 요청 있음',
    instrument_claimed_earlier: '앞선 요청이 같은 종목을 차지',
    beyond_frame_budget: '송신 예산 밖',
    arb_competing: '경쟁 기회에 밀림',
    arb_insufficient_cash: '배분 — 현금 부족',
    arb_pending_exposure_limit: '배분 — 대기 노출 한도',
    arb_instrument_concentration: '배분 — 종목 집중 한도',
    arb_sector_concentration: '배분 — 섹터 집중 한도',
    arb_denied: '배분 거부',
    // FLOW-1018 §1-7 TP1 guard(한 로트 · 절반 보호)
    mark_ge_tp1: '현재가 ≥ TP1',
    lot_qty_ge_2: '보유 2주 이상(절반 guard 가 1주 이상)',
    tp1_guard_set: 'TP1 guard 걸림(절반의 손절선)',
    price_le_guard_line_raw: '원 체결가 ≤ TP1 guard 선',
    tp1_guard_stop_selling: 'TP1 guard 몫의 보호 매도 작동 중',
    // 불타기 다섯 관문(거절 코드 pyramid_*)
    tp1_sold_or_waived: 'TP1 첫 일부 익절 끝남(또는 옛 lot 의 guard · 단타 선), 또는 선 없이 진짜 본절',
    tp1_part_due: 'TP1 도달, 첫 일부 익절(스윙 3분의 1 · 단타 절반) 아직 안 함',
    first_part_sold: 'TP1 첫 일부 익절이 한 주 이상 팔림 — 나머지 본절',
    pullback_since_last_add_or_tp1: 'TP1·직전 추가 뒤 눌림(트레일 확정 저점 상승)',
    price_clear_of_upper_limit: '상한가 5 % 밖(KR · US 로트는 늘 참)',
    room_over_stop: '현재가가 손절보다 일봉 ATR 1.0 이상 위',
    add_keeps_average_under_stop: '1주 이상 사도 새 평단 ≤ 손절',
    // 과열 조임(pm b6_heat)
    wide_up_bars_3: '최근 확정 일봉 셋 모두 넓은 양봉(범위 ≥ 1.5 ATR14 · 상단 4분의 1 마감)',
    d1_overheated: '일봉 종가 > 과열선(EMA20 + 3 ATR)',
    // 그 밖
    m5_reclaim_protected_failed: '지킬 존 재탈환 실패(닿은 뒤 확인 전 5분봉 종가가 존 하단 × (1 − b) 아래)',
    human_buy_working: '사람의 매수 주문 작동 중(같은 계좌 · 종목)',
    // 관리 프로필(단타 · 스윙)과 단타 로트
    profile_day: '관리 프로필 = 단타',
    profile_swing: '관리 프로필 = 스윙',
    day_trail_started: '단타 로트 트레일 시작(TP1 도달 · 급등 잡힘 · 진짜 본절로 TP 선 면제)',
    swing_trail_known: '스윙 트레일 가격 있음 — 일봉 ATR 과 확정 일봉 높은 저점 또는 체결 뒤 일봉 종가',
    day_climax_seen: '단타 로트 장중 클라이맥스 잡힘(15분봉 범위 ≥ ATR 2 배 · 같은 시각 거래량 3 배 이상 · 평단 위 마감)',
    day_surge_part_due: '급등 몫 1/3 아직 안 팔았고 진짜 본절 있음',
    // 강한 지지·저항대
    band_breakout_floor_known: '강한 대 위로 돌파 확인 — 그 바로 아래 바닥 가격 있음',
    band_reject_due: '강한 대에서 거부 확인, 종가 ≥ 평단 + 왕복 비용 — 전량 익절',
    band_half_due: '강한 대에서 첫 불분명 판정 — 절반 익절 요청, 아직 기록 전',
    // 재돌파 · 흡수 추가(FLOW-1018 §1-5 · §1-8)
    held_brk_setup_fired: '보유 종목에 돌파 계열 셋업 발동(E > 평단 · X > 손절) — 재돌파 추가 후보',
    adverse_reduce_filing: '진입 뒤 아직 덜어내지 않은 악재 공시(감자 · 불성실공시 · 유증 · CB/BW)',
    adverse_trim_filled: '마지막으로 덜어낸 악재 공시의 매도 끝남(1주 이상 팔림)',
    absorb_reclaim_after_trim: '흡수 되찾기 판정일이 마지막 덜어내기 등록일 이후',
    held_absorb_fired: '보유 종목에 악재 흡수 되찾기(F4) 셋업 발동',
    absorb_add_taken_for_filing: '그 공시의 흡수 추가를 이미 했음(공시당 한 번)',
    absorb_add_price_gt_stop: '가격 > 되찾기 바닥으로 올린 손절',
    absorb_add_within_initial_r: '판 수량 안에서 1주 이상 되사도 열린 위험 ≤ 처음 1R',
    absorb_add_request: '요청한 추가 = 로트를 묶은 공시의 흡수 추가(경고 동결이 막지 않는 한 건)',
    rung_is_absorb_add: '이 다리 = 로트를 묶은 공시의 흡수 추가',
    // FIX-1025 H6 눌림 저점 불타기(V2 사다리 고정 패키지)
    pyramid_rule_v1: '패키지가 V2 사다리 고정이 아님 — 옛 불타기 행(돌파 · 신고가 · 존)',
    pyramid_rule_v2: '패키지가 V2 사다리 고정 — 불타기 = 눌림 저점 확인 추가',
    d1_ema20_over_ema50: '일봉 EMA20 > EMA50(추세 유지)',
    d1_close_over_ema50: '마지막 완료 일봉 종가 > EMA50(추세 유지)',
    pullback_low_confirmed: '직전 추가(없으면 첫 체결) 뒤 일봉 눌림 저점 확인(다음 양봉이 전봉 고가 위 마감, 또는 저점 봉이 E · 피벗 · EMA20 에서 아래꼬리 반등)',
    pullback_stop_keeps_average: '추가와 함께 올릴 손절(눌림 저점 − 0.25 ATR)에서 1주 이상 사도 새 평단 ≤ 그 손절(수익 반납 방지)',
    pullback_add_sized: '그 손절 기준 추가 수량(직전 다리 × 비율, 평단 상한 안) 1주 이상이고 손절 < 가격',
    // FIX-1025 C4 · H4 사다리 다리
    leg_within_reserve_atr: '다리 발동가 ≥ 현재가 − 진입 ATR(1 ATR 안 — 현금 잡음 · 걸림, 밖이면 대기)',
    price_over_entry_plus_1atr: '가격 > 평단 + 일봉 ATR(손절 올림이 계획 다리 구간 안으로 갈 수 있음)',
    // 사람의 로트 · 선 · 익절
    human_manual_lot: '사람의 로트(사람이 고른 플레이북이 관리, 시스템은 위험을 더하지 않음)',
    human_lines_set: '로트 손절보다 높은 사람의 손절선 있음',
    price_le_human_line_raw: '원 체결가 ≤ 사람의 가장 높은 손절선',
    human_line_selling: '사람의 손절선 매도 작동 중',
    rung_is_persons_leg: '이 다리 = 사람의 다리(티켓 다리 · 사람의 추가)',
    person_take_profit_held: '사람이 시스템 익절 매도를 취소함 — 다음 세션까지 기다림',
    take_profit_resting: '이 종목의 작동 중 매도 = 익절 터치 주문',
    request_is_take_profit: '이 요청 = 익절 터치 주문',
    venue_refuses_buy_beside_sell: '이 계좌 증권사는 같은 종목 매도 작동 중 매수를 받지 않음(Toss)',
    // 진입 관문
    pre_open_orders: '시장이 다음 정규장 지정가를 개장 전에 받는 시각(KR 08:30부터 · US 프리마켓)',
    entry_grade_not_admitted: '점수는 기준 위지만 등급이 진입 허용 등급(기본 A · B) 밖',
    entry_grade_ungraded: '등급을 매기는 패키지인데 플레이북에 점수 표가 없음 — 등급 없음',
    entry_stock_grade_not_admitted: '셋업 점수는 통과했지만 종목 자체 등급이 진입 허용 등급(기본 S · A) 밖이거나 등급 없음',
    entry_ai_not_final: '셋업 점수 · 등급 · 종목 등급을 다 통과했지만 이번 세션 AI 최종 선정이 관심 또는 제외 — 새로 진입하지 않음(AI 판정이 없으면 규칙대로)',
    entry_earnings_ahead: '실적의 첫 반응 세션이 진입 창(기본 오늘 장후 · 다음 세션 · 그다음 세션 장전) 안인데 AI 실적 판단이 없음 — 발표 반응 뒤까지 새로 진입하지 않음(국장 · 미장 같은 규칙, 발표일을 모르면 막지 않음)',
    entry_ai_earnings_defer: '실적이 진입 창 안인데 AI 가 실적 하회 또는 발표 반응 하락(확신 중 이상)을 예상 — 발표 뒤로 미룸(국장 · 미장 같은 규칙)',
    entry_d3_filter_hit: '하락 추세 지지 사다리(D3) 진입 — 3년(756세션) 고점 대비 54.3 % 넘게 빠졌거나 최신 연간 영업이익이 적자라 새로 진입하지 않음(모르는 쪽은 거르지 않음)',
    entry_ladder_story_weak: '모으기 사다리인데 카드 이야기 등급이 B · C',
    entry_reentry_cooldown: '손절(익절이 아닌 청산)로 정리한 종목 — 그 세션 나머지와 다음 세션은 어떤 전략으로도 새로 사지 않음',
    entry_rebuy_above_exit: '재매수 관찰 중인데 진입 E 가 익절 가격 아래가 아니거나 지지 셋업이 아님',
    entry_junk_now: '진입 종목이 지금 잡주 규칙에 걸림',
    add_junk_now: '보유 종목이 지금 잡주 규칙에 걸림 — 모든 새 매수 멈춤',
    add_stock_grade_not_admitted: '보유 종목의 자체 등급이 전략 허용 등급(S · A) 밖이거나 등급 없음 — 시스템의 추가 매수(본진입 · 사다리 · 불타기 · 흡수) 멈춤, 손절 · 청산은 그대로',
  },
  /** N-PORT 보유 잔고의 단위(Form N-PORT C.2 units). */
  nportUnit: {
    NS: '주',
    PA: '원금',
    NC: '계약',
    OU: '그 밖 단위',
  },
  /** N-PORT 보유의 자산 종류(Form N-PORT C.4 assetCat). */
  nportAssetCat: {
    EC: '보통주',
    EP: '우선주',
    DBT: '채권',
    UST: '미국 국채',
    STIV: '단기 투자',
    LON: '대출',
    RA: '환매조건부',
    RE: '부동산',
    COMM: '상품',
    SN: '구조화 채권',
    AMBS: '기관 주택저당증권',
    'ABS-MBS': '비기관 주택저당증권',
    'ABS-APCP': '자산담보 기업어음',
    'ABS-CBDO': '담보부 채권',
    'ABS-O': '그 밖 자산담보증권',
    DE: '주식 파생',
    DIR: '금리 파생',
    DFE: '환 파생',
    DCR: '신용 파생',
    DCO: '상품 파생',
    DO: '그 밖 파생',
    OTHER: '그 밖',
  },
  /** 원자의 참 · 거짓 · 모름(판단 층 Kleene 값). */
  judgeTruth: {
    T: '참',
    F: '거짓',
    U: '판정 불가(입력 없음)',
  },
  /** 사다리 다리 종류(stock_position RungKind). */
  judgeRungKind: {
    LADDER: '사다리 다리',
    PYRAMID: '불타기',
    MAIN: '본진입',
  },
  /** 종목 마스터 일일 갱신(us-daily) 이 하루를 건너뛴 원인 코드(보고서 v3 `cause`). */
  symbolMasterCause: {
    DIRECTORY_COPY_REPLACED: '그날 거래소 목록 사본이 다음 날 보관으로 바뀜 — 그날은 판정할 수 없음(nasdaqtrader 약관: 사본 1부만 보관)',
    DIRECTORY_COPY_HELD: '보류된 날의 거래소 목록 사본을 지키느라 그날 목록은 보관하지 않음 — 그날은 판정할 수 없음(보류가 풀리면 다시 보관)',
  },
  /** TP1 · TP2 선의 근거(stock_strategy playbook::tp1 Basis::spelling — 보유 행 tp_lines.tp1_basis · tp2_basis). */
  tpBasis: {
    STRONG_BAND: '가까운 강한 저항 띠',
    BAND: '저항 띠(강도 무관)',
    SWING_HIGH: '최근 확정 일봉 스윙 고점',
    ATR_CAP: '기준가 + 3 ATR 상한',
  },
  /** 사다리 다리 상태(stock_position RungStatus — 시나리오 보드 다리 표지). */
  rungStatus: {
    PLANNED: '계획만(주문 전)',
    WORKING: '주문 걸림',
    CANCEL_PENDING: '취소 요청 — 브로커 답 대기',
    FILLED: '체결',
    REAPED: '취소 확인 — 남은 수량 풀림',
    DISCARDED: '주문 전에 폐기(가격이 관통 · 다른 길로 해소 · 셋업 끝)',
  },
  /** 사다리 다리의 결말(시나리오 보드 다리 `state` — OVERHAUL-1103 O-24, 러너 관리 기록 · 재무장 규칙으로 서버가 읽음). 축 이름표의 짧은 말. */
  legState: {
    PLANNED: '대기',
    WORKING: '걸림',
    CANCELLING: '취소 중',
    FILLED: '체결',
    CARRIED: '만료',
    ENDED: '취소',
    WITHDRAWN_BELOW_STOP: '손절선 아래로 거둠',
    DISCARDED: '폐기',
  },
  /** 심볼 마스터가 적은 종목 종류(`stock_symbol::InstrumentClass` — 종목분석 머리 `instrument_class`, plan/UI.md §26.0). */
  instrumentClass: {
    STOCK: '주식',
    ETF: 'ETF',
    ETN: 'ETN',
    ETP: '상장지수상품',
    REIT: '리츠',
    INFRA_FUND: '인프라 투융자회사',
    DR: '예탁증권',
    FOREIGN_SHARE: '외국 주권',
    INVESTMENT_COMPANY: '투자회사',
  },
  /** N-PORT 펀드 보유의 직전 보고 대비 상태(8f `ui.nport_stock_holders.v1` · `ui.nport_fund.v1` status, plan/UI.md §26.0). */
  fundStatus: {
    NEW: '새로',
    ADDED: '늘림',
    CUT: '줄임',
    UNCHANGED: '그대로',
    EXITED: '빠짐',
    FIRST_SEEN: '처음 보임',
  },
  /** G13 봇 판단 표의 대상(judge_view entity_kind). */
  judgeEntity: {
    LOT: '보유 로트',
    CANDIDATE: '후보',
    ENTRY_REQUEST: '진입 요청',
  },
  /** G13 판단 층의 기계(stock-judge machines · 러너 manage/view.rs) — 이름만, 뜻은 러너 표. */
  judgeMachine: {
    pm: '관리(손절 · 본절 · 추적)',
    'pm.tp1': 'TP1 guard(절반 보호 · TP2)',
    exit: '청산 판단',
    invalid: '핵심 무효화 감시',
    'zone.support': '존 — 돌파한 띠',
    'zone.resist': '존 — 저항 띠',
    'zone.add': '존 — 추가 매수',
    ladder: '사다리(다리 · 본진입 · 불타기)',
    'ladder.rearm': '사다리 재무장',
    extended: '연장 세션 이탈',
    'gate.freeze': '불타기 동결(공시)',
    gate: '관문',
    entry: '진입',
    scenario: '셋업',
    candidate: '후보',
    arbitration: '배분',
  },
  /** G13 기계 상태(`<기계>.<상태>` — 러너 표의 철자, 뜻은 stock-judge machines.rs 의 설명 그대로). */
  judgeState: {
    'pm.Live': '관리 중',
    'pm.tp1.Unset': 'TP1·TP2 아직 안 그림 — 첫 체결 뒤 첫 봉에서 한 번',
    'pm.tp1.Set': 'TP1·TP2 그림 — TP1 닿기를 기다림',
    'pm.tp1.Deferred': 'TP1 닿음 — 매도·매수가 작동 중이라 guard 를 미룸(막힘이 풀리는 첫 틱에 건다)',
    'pm.tp1.Guarded': 'guard 걸림 — 절반은 guard 선 또는 TP2 에서, 나머지는 구조 관리',
    'pm.tp1.Waived': 'guard 없음 — 선을 못 그렸거나 보유 2주 미만, 구조 관리만',
    'pm.tp1.PartDue': 'TP1 닿음 — 첫 분할 익절(스윙 1/3 · 단타 1/2)을 다음 봉에 팔고, 판 뒤 나머지 손절을 본절로',
    'exit.Holding': '보유 — 청산 결정 없음',
    'exit.XBrokenLoss': '무효선 X 를 평단 아래 종가로 이탈 — 손절 청산이 나갈 때까지 유지',
    'exit.XBrokenProfit': '무효선 X 를 평단 이상 종가로 이탈 — 익절 청산이 나갈 때까지 유지',
    'exit.StarterExitWanted': '스타터 로트의 셋업이 무효로 닫힘 — 매도가 나갈 때까지 청산 대기',
    'extended.Quiet': '대기 중인 연장 세션 이탈 없음',
    'extended.BreachedUnorderable': '연장 세션 이탈 — 이 계좌는 그 세션에 주문할 수 없어 정규장 시작에 다시 판단',
    'zone.resist.Idle': '보는 저항 띠 없음',
    'zone.resist.Watching': '가까운 띠를 보는 중',
    'zone.resist.Touched': '보던 띠에 닿음',
    'zone.support.None': '돌파한 띠 없음',
    'zone.support.Broken': '띠를 돌파함',
    'zone.support.Retested': '돌파한 띠를 다시 시험함',
    'zone.add.None': '대기 중인 추가 매수 없음',
    'zone.add.PendingBreakout': '돌파의 추가 매수 대기',
    'zone.add.PendingRetest': '재시험의 추가 매수 대기',
    'invalid.Watching': '감시 중 — 걸린 조건은 기록된 코드',
    'ladder.Ladder': '사다리',
    'ladder.Planned': '계획(주문 전)',
    'ladder.Working': '주문 걸림',
    'ladder.CancelPending': '취소 요청',
    'ladder.Filled': '체결',
    'ladder.Reaped': '거래처가 끝냄(만료 · 취소)',
    'ladder.Discarded': '버림',
    'ladder.rearm.On': '다리 재무장 가능',
    'ladder.rearm.OffKill': '재무장 끝 — 이 로트에 킬',
    'ladder.rearm.OffScenarioClosed': '재무장 끝 — 후보의 셋업이 닫힘',
    'gate.freeze.Frozen': '동결 — 이 공시 뒤로 새 다리 · 추가 매수를 내지 않음',
    'gate.freeze.Clear': '동결 없음',
    'gate.Requested': '새로 판단',
    'gate.HeldTruth': '증권사 장부 확인을 기다리며 보류',
    'gate.HeldQuote': '호가를 기다리며 보류',
    'gate.RefusedToday': '이 장에 거래처가 이 로트의 진입을 거부함',
    'entry.Watch': '관찰',
    'entry.Armed': '장전',
    'entry.Triggered': '발동 — 자본 · 집행 · 관리로 넘어감',
    'entry.OrderPending': '주문 대기',
    'entry.Active': '로트 활성',
    'scenario.Own': '처음 셋업',
    'scenario.BrkPb': '돌파 뒤 눌림으로 고침',
    'scenario.Support': '지지 띠로 고침',
    'scenario.Closed': '닫힘',
    'candidate.Absent': '열린 후보 없음',
    'candidate.Discovered': '발견',
    'candidate.Observing': '관찰 — 셋업 전',
    'candidate.ScenarioReady': '셋업 붙음',
    'candidate.Closed': '닫힘',
    'arbitration.Requested': '배분 요청',
  },
  /** §22 운영 명령 이름표(대표님 2026-09-26 "명칭을 명확하게") — 뜻은 러너 실제 동작 그대로(아래 COMMAND_EFFECT). */
  humanCommand: {
    PAUSE_NEW_RISK: '신규 진입 일시정지',
    RESUME_NEW_RISK: '신규 진입 재개',
    // 킬은 러너 · stockctl 이 건다(데스크는 걸지 않음) — 명령 기록에 그 영수증이 남아 이름표만 둔다.
    KILL_ACTIVATE: '긴급 차단(킬) 켜기',
    KILL_RELEASE: '긴급 차단(킬) 해제',
    REQUEST_RECONCILE: '장부 대사 요청',
    DRAIN: '봇 정상 종료',
    STOP: '봇 끄기',
    // §9-2 실거래 계좌의 켜기 · 끄기(자동매매 실거래 패널).
    LIVE_ENABLE: '실거래 켜기',
    LIVE_DISABLE: '실거래 끄기',
    // §9-3 · §9-6 사람의 주문(주문 창).
    NEW_ENTRY: '신규 진입(매수)',
    ADD: '추가 매수',
    REDUCE: '줄이기(매도)',
    EXIT: '청산(전량 매도)',
    ORDER_CANCEL: '주문 취소',
    ORDER_MODIFY: '주문 정정',
    STOP_RAISE: '손절 올림',
    TP_LINE: '익절선',
    LOT_LINES: '줄 바꾸기(손절 · 익절 · 무효)',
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
  commandBlock: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  commandIntake: {
    ACCEPTED: '접수(화면의 revision 그대로)',
    ACCEPTED_STALE: '접수(revision 이 바뀌었지만 보호 명령이라 통과 · 기록됨)',
    REJECTED: '접수 거부',
  },
  /** stock-surface `RejectReason` — 원장의 거부 코드. */
  rejectReason: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
    fiscal: '회계 분기',
    source: '일정 출처',
    hour_ko: '발표 시점',
  },
  earningsBasis: {
    pattern: '과거 공시 패턴으로 추정',
    statutory: '법정 제출 기한',
  },
  earningsHour: {
    bmo: '장 시작 전',
    amc: '장 마감 뒤',
    dmh: '장중',
    BMO: '장 시작 전',
    AMC: '장 마감 뒤',
    DURING: '장중',
    UNKNOWN: '시각 미정',
  },
  /** 실적 일정 출처(earnings_events.v1 `source`, O-17 · O-17b) — 두 시장 같은 말. */
  earningsSource: {
    FINNHUB_CALENDAR: '발표 확정 (Finnhub 실적 일정)',
    DART_IR: 'IR 공시 (DART)',
    DART_PRELIMINARY: '잠정실적 공시 (DART)',
    KR_PRELIMINARY_PATTERN: '잠정실적 접수 패턴 추정',
    KR_PERIODIC_PATTERN: '정기보고서 제출 패턴 추정',
    KR_PERIODIC_DEADLINE: '정기보고서 법정 기한 추정',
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
  /** 기준가의 원천(세대 29: 서버가 읽을 때 고름 · 세대 28 이전: 러너 `runtime_mark.source`). */
  markSource: {
    LIVE_QUOTE: '수집기 실시간 시세',
    KIS_SWEEP: 'KIS 지도 시세 스윕',
    BROKER_ROW: '증권사 잔고 현재가',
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
    'pinned scenario valid_until elapsed': '고정 셋업 유효 기한 지남',
    'scenario queue reached TRIGGERED': '대기열 — 트리거 도달',
    'scenario queue reached SUBMITTED_LEG1': '대기열 — 1차 주문 제출',
    'position created from exact originating scenario revision': '이 셋업 개정으로 포지션 생성',
    'originating scenario passed entry gate before position creation': '포지션 생성 전 진입 관문 통과',
    price_stop: '가격 손절선 도달',
    price_below_scenario_stop: '셋업 손절선 아래',
    loose_fill: '느슨한 체결',
    force_at_edge: '경계 강제',
    c1c_retest: '돌파 뒤 재시험(일봉)',
    c1c_retest_minute: '돌파 뒤 재시험(분봉)',
    invalidation: '무효 조건 충족',
    maturation: '신호 성숙',
    screener: '스크리너',
    deep_entry: '깊은 진입',
    scenario_unfilled: '셋업 미체결',
  },
  dataSource: {
    krx_openapi: 'KRX Open API',
    kis_index_daily: 'KIS 지수 일봉',
    kis_overseas_dailyprice: 'KIS 해외 일봉',
    kis_daily: 'KIS 일봉',
    yahoo: '야후 파이낸스',
    // 흐름 지도의 원천(가중 근거 · 원천 기준일 줄, O-29 11-04).
    krx_openapi_daily: 'KRX Open API 일별',
    kis_value_master: 'KIS 종목 마스터(시가총액)',
    kis_sector_master: 'KIS 업종 마스터',
    kis_sector_names: 'KIS 업종 이름',
    kr_sector_etf_holdings: '국장 업종 ETF 구성',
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
    scenario_evaluation_jobs: '셋업 평가 작업',
    scenarios: '셋업',
    sector_rs: '섹터 상대강도',
    signal_scorecard: '신호 성적표',
    source_health: '원천 건강',
    stock_ownership_radar: '지분 변동',
    system: '시스템',
    trading_scenario_views: '매매 셋업 보기',
    us_market: '미장 시장',
    watchlist: '관심종목',
    watchlist_news: '관심종목 뉴스',
    // 브리핑 사건 · 달력 원천 구획(ui.event_radar.v1 · ui.calendar.v1 `sources`) — 구획 상태 줄이 원천 이름을 말로(2026-10-26 폰 점검).
    kr_ownership_events: '국장 지분 공시',
    us_ownership_events: '미장 지분 공시',
    kr_disclosures: '국장 공시',
    semantic_disclosures: '공시 해석',
    semantic_news: '뉴스 해석',
    semantic_figures: '인물 발언 해석',
    kr_macro: '국장 경제 일정',
    macro_analysis: '지표 해석',
    us: '미장 일정',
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
    // 국장 증권사 의견(KIS invt_opnn 원문)의 영문 철자 — 11-04 팬오션 LS증권 'Buy' · 유진투자 'NotRated'(O-29).
    Buy: '매수',
    Hold: '보유',
    Sell: '매도',
    StrongBuy: '적극 매수',
    TradingBuy: '단기 매수',
    Outperform: '시장 수익률 상회',
    Marketperform: '시장 수익률',
    MarketPerform: '시장 수익률',
    Underperform: '시장 수익률 하회',
    Neutral: '중립',
    NotRated: '의견 없음',
    NR: '의견 없음',
  },
  /** 미국 리서치 구성의 원천 건강(생산자 `us_research.components[].health`). */
  researchHealth: {
    LIVE: '최신',
    STALE: '지연',
    UNSUPPORTED: '원천 없음',
    MISSING: '없음',
    PARTIAL: '일부',
  },
  // ── 러너 후보 등급·화면(candidate_grade) · 요청형 시나리오 ──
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
    absent_producer: '생산자 없음',
    undecided: '판정 못 함',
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
  predicate: {
    level_respect: '레벨 지킴',
    rvol_confirm: '상대 거래량 확인',
    spread_ok: '호가 스프레드 정상',
    trigger_level_break_intraday: '장중 트리거 레벨 이탈',
    structure_break_intraday: '장중 구조 이탈',
    rvol_collapse: '상대 거래량 붕괴',
    sector_rs_break: '섹터 상대강도 이탈',
    vwap_loss_intraday: '장중 VWAP 이탈',
    scenario_not_expired: '셋업 유효기간 안',
    evidence_keys_present: '선언한 근거 입력 존재',
    pit_cutoff_not_future: '가설 기준시점이 미래가 아님',
  },
  floorSource: {
    base_low: '베이스 저점(지지 구간 하단)',
    base_low_absent: '지지 구간 없음 — 돌파 레벨',
    base_low_too_deep: '지지 구간이 너무 깊음 — 돌파 레벨',
    pullback_zone_lo: '눌림 지지 구간 하단',
    declared_deeper_than_zone: '선언 레벨이 구간보다 깊음',
    declared_too_deep: '선언 레벨이 너무 깊음',
  },
  scenarioVerdict: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
  /** S04 시나리오 생산자의 두 관문(factory.rs 거부 순서) — 이름은 관문, 통과·미달은 서버 `passed`. */
  scenarioGate: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** §18.1 청산 분류 — 러너 매도 사유 + 그때의 손절(최초·올림·TP1 뒤 본전·TP2 뒤 추적)으로 서버가 정한 코드. */
  altExitRule: {
    CLIMAX_EMA20_3ATR: '과열 전량 익절(종가가 20일 평균 + 3 ATR 위)',
    CLIMAX_EMA20_4ATR: '과열 전량 익절(종가가 20일 평균 + 4 ATR 위)',
    ONEIL_25PCT_15S: '진입 15거래일 안 +25% 전량 익절',
    RUN_7OF8_15PCT: '8일 중 7일 상승 ∧ +15% 전량 익절',
  },
  exitClass: {
    HUMAN: '수동 청산',
    UNKNOWN: '청산 사유 기록 없음',
    // FLOW-1018 §1-7 '프로필'(T1) — 시스템 익절 갈래(성과 분류 kernel.rs).
    BAND_REJECT_TAKE_PROFIT: '익절 — 강한 저항대 거부(로트 전부)',
    BAND_UNCLEAR_HALF: '익절 — 강한 저항대 애매(절반)',
    DAY_SURGE_PART: '익절 — 단타 급등(3분의 1)',
    TP1_LINE_SELL: '익절 — TP1 선(단타, 로트 전부)',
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
  verdict: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  verdictStatus: {
    FIRED: '해당',
    NOT_FIRED: '해당 없음',
    INSUFFICIENT_SAMPLE: '표본 부족',
  },
  reviewStage: {
    SCENARIO: '셋업 전 탈락',
    TRIGGER: '트리거 전 탈락',
    FILL: '체결 전 탈락',
  },
  funnelDrop: {
    OPEN: '진행 중',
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
    GDP: 'GDP(국내총생산) — 경제 전체가 만든 부가가치(성장률)',
    PCE: '개인소비지출 물가 — 가계 소비 전반의 가격 변화',
    // Census 경제지표 발표일정(2026-10-18 — ForexFactory 퇴출 뒤 공식 일정)
    RETAIL_SALES: '소매판매(속보) — 소매·음식점 매출로 본 소비 경기',
    DURABLE_GOODS: '내구재 주문(속보) — 기업 설비·내구 소비재 주문의 흐름',
    HOUSING_STARTS: '주택 착공·허가 — 신규 주택 건설의 흐름',
    NEW_HOME_SALES: '신규 주택 판매 — 새로 지은 단독주택의 판매',
    TRADE_BALANCE: '상품·서비스 무역수지 — 수출입 차이',
    BOK_MPC: '한국은행 금융통화위원회 통화정책방향 결정회의 — 기준금리 결정(일정은 공지 날짜만)',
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
    SCENARIO: '가능한 셋업',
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
    NO_PLAN: '셋업 없음',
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
    DESK_PATTERN: '종목 패턴 셋업',
  },
  /** 구조가 서지 않은 셋업의 첫 실패 조건(02 SB-69 — `stock_data::screen::setups::ABSENT_CAUSES` 고정 104개, 수치는 서버 원문). */
  setupAbsentCause: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** 종목 패턴 시나리오가 없는 이유(서버 `desk_pattern.causes` · 쌍의 `cause` 코드). */
  deskPatternCause: {
    D1_HISTORY_SHORT: '일봉 이력 부족',
    LEVEL_FACT_MISSING: '레벨 사실 없음 — 러너의 합류 레벨이 데스크가 읽는 러너 사실에 없어 셋업의 무효화선으로 그림',
    CLOSE_BELOW_X: '종가가 무효선 X 아래 — 구조가 깨짐',
    M1_UNREADABLE: '레이크 분봉을 읽을 수 없음',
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
  planAgainst: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** 계좌의 실행 장소(서버 `venue_kind` — 저장된 실행 모드에서 정함). */
  venue: {
    SHADOW: '퇴역한 Shadow 장부',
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
  paperReason: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** 상태 파일에 이 계좌가 어떻게 있는지(서버 `venue.status`). */
  venueReport: {
    REPORTED: '집행기 보고 있음',
    NOT_DECLARED: '모의 계좌 미선언',
    NOT_REPORTED: '선언됐으나 집행기 보고 없음',
    UNREADABLE: '상태 파일을 읽지 못함',
  },
  fileFreshness: {
    FRESH: '최신',
    STALE: '낡음',
    NOT_JUDGED: '낡음 판정 없음',
  },
  /** 확인 필요 주문의 출처(서버 `unknown_orders[].source`). */
  unknownSource: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
  /** execution_reconcile 상태. */
  /** 실거래 장부 보유 한 종목 — 러너 장부 대 토스(서버 판정 `agreement`). */
  holdingAgreement: {
    MATCH: '일치',
    QTY_DIFFERS: '수량 다름',
    BOOK_ONLY: '러너 장부에만 있음',
    BROKER_ONLY: '토스에만 있음',
    NOT_COMPARED: '비교 안 함',
  },
  /** 실거래 장부 주문 하나 — 집행 장부 대 토스의 같은 번호 주문(서버 판정 `agreement`). */
  orderAgreement: {
    MATCH: '일치',
    OPEN_DIFFERS: '진행 여부 다름',
    FILLED_DIFFERS: '체결 수량 다름',
    BROKER_MISSING: '토스 기록에 없음',
    NO_BROKER_ID: '토스 번호 전',
    NOT_COMPARED: '비교 안 함',
  },
  /** 토스 예비 손절(조건부 시장가 매도) 행의 상태. */
  backupState: {
    PENDING_CREATE: '거는 중',
    WATCHING: '걸려 있음',
    PENDING_MODIFY: '고치는 중',
    PENDING_CANCEL: '거두는 중',
    UNKNOWN: '답을 잃음 — 토스 목록으로 확인 중',
  },
  /**
   * 매도 체결이 무엇으로 끝났는지(서버 `outcome` — 정민님 2026-11-03 "tp1근처면 익절 평단 근처면 본절"): 수수료 · 세금 뺀 실현손익이 판
   * 주식 원가의 ±본절 폭(국장 0.5% · 미장 0.8%) 위 · 안 · 아래. 매도 줄의 큰 말 — 주문 목적(`orderPurpose`)은 어떻게 팔았는지(작은 말).
   */
  saleOutcome: {
    TAKE_PROFIT: '익절',
    BREAKEVEN: '본절',
    STOP_LOSS: '손절',
  },
  /**
   * 집행 주문의 목적 — 서버가 실은 편입 여부 · 러너 의도 id 의 목적 칸(`…#계좌:<목적>:<ns>`) · 계획 목적(orderBook `purposeOf`).
   * 어떻게 팔았는지(기제)의 말이다 — 익절 · 본절 · 손절(결과)은 체결의 `saleOutcome` 이 말한다. 그래서 선(線)에 닿아 판 매도는 결과를
   * 단정하는 '손절'이 아니라 그 선의 이름으로(평단 위로 올린 손절선에 닿아 판 것은 본절 · 익절, 정민님 2026-11-03).
   */
  orderPurpose: {
    ENTRY: '신규 진입',
    // 의도 id 에 목적 칸이 없을 때 서버가 싣는 러너 계획 목적(`$.plan.purpose` — 편입 아닌 매수 쪽 ADD 는 신규 진입)과 편입 주문.
    REDUCE: '일부 매도',
    EXIT: '청산',
    PROTECTIVE_EXIT: '보호 청산',
    ADOPTED_SELL: '편입 매도(증권사 직접 거래)',
    ADOPTED_BUY: '편입 매수(증권사 직접 거래)',
    LADDER_LEG: '분할매수',
    PYRAMID: '불타기',
    PROTECTIVE_STOP: '손절선 이탈 · 보호 매도',
    PROTECTION_DEADLINE: '보호 기한 청산',
    EXIT_DAY_SURGE_PART: '급등 부분 익절',
    EXIT_TP1_PART: 'TP1 첫 일부 익절',
    FAILED_BREAKOUT: '돌파 실패 청산',
    TAKE_PROFIT: '익절',
    INVALIDATION: '무효화 청산',
    EXIT_BY_AVG_STOP_LOSS: '평단 기준 손절',
    EXIT_BY_AVG_TAKE_PROFIT: '평단 기준 익절',
    TP1_GUARD_STOP: '1차 익절 뒤 보호선 이탈',
    TP_LINE: '익절선',
    TP_LIMIT: '익절 지정가',
    TP1: '1차 익절',
    TP1_HALF: '1차 익절(절반)',
    TP2: '2차 익절',
    TP1_LINE_SELL: '1차 익절선 매도',
    TRAIL: '트레일 청산',
    TRAIL_STOP: '트레일선 이탈',
    EXIT_BAND_UNCLEAR_HALF: '저항대 불확실 — 절반 청산',
    EXIT_BAND_REJECT_TAKE_PROFIT: '저항대 거부 익절',
    EXIT_HUMAN_STOP_LINE: '사람이 정한 손절선',
    INVALIDATION_JUDGEMENT: '무효화 청산',
    // 러너 PM 매도 · 추가 매수의 의도 id 목적 칸 = 그 결정의 원인 코드(stock-host `Cause::code` — `pm:<로트>#<계좌>:<원인>:<ns>`).
    // 주문을 내는 원인만(기록 · 손절 상향 · 다리 철회 같은 주문 없는 원인은 이 칸에 오지 않는다). 뜻 = 사유 레지스트리 `ko` 의 짧은 말.
    PM_TP1_LINE_SELL: '1차 익절선 매도',
    PM_TP1_LINE_SELL_RETRY: '1차 익절선 매도 재시도',
    PM_TP2_TAKE_PROFIT: '2차 익절',
    PM_TP_ZONE_REJECT: '저항 구간 거부 익절',
    GIVEBACK: '수익 반납 청산',
    REVERSE_SIGNAL: '역신호 청산',
    TAKE_PROFIT_1: '1차 익절',
    TAKE_PROFIT_2: '2차 익절',
    HOLDING_LIMIT: '보유 한도 청산',
    TIME_STOP: '시간 손절',
    HUMAN_PROTECT: '직접 전량 매도',
    HUMAN_REDUCE: '직접 일부 매도',
    HUMAN_ADD: '직접 추가 매수',
    HUMAN_TP: '직접 익절선 매도',
    ADVERSE_DISCLOSURE: '악재 공시 청산',
    ADVERSE_REDUCE: '악재 공시 일부 매도',
    ANTICIPATORY_STOP: '선제 손절',
    CLOSE_CONFIRM_BREAK: '종가 이탈 청산',
    TARGET_REACHED: '목표가 도달 청산',
    THESIS_INVALIDATED: '시나리오 무효 청산',
    AFTER_H_BREACH: '시간외 이탈 보호 매도',
  },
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
  /** 러너가 모의 계좌를 계획하는지(`paper_account_status.v1` state). */
  runnerPaperState: {
    OPEN: '러너 편입',
    EXCLUDED: '러너 제외',
  },
  /** 러너가 모의 계좌를 뺀 사유 코드(`PAPER_ACCOUNT_*`). */
  runnerPaperReason: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
  planStarter: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER)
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
  /** DESK-1018 C4 알림 센터 — 알림 종류(서버 `ui.alert_feed.v1` `kind`, `alert_feed.rs` `Kind::code`). */
  alertKind: {
    LIVE_APPROVAL_CHANGED: '실거래 자동매매 켜짐 · 꺼짐',
    PROTECTIVE_SELL_PLACED: '보호 매도 제출',
    PROTECTIVE_SELL_FILLED: '보호 매도 체결',
    EXIT_REJECTED: '매도 거부 — 주문 전 점검 또는 증권사가 청산 · 보호 매도를 받지 않음',
    TP1_HALF_STOP_SET: 'TP1 도달 · 절반 손절선 생김',
    TP1_HALF_STOP_FILLED: 'TP1 절반 손절 체결',
    BREAKEVEN_MOVE: '본절 이동',
    PYRAMID_ADD: '불타기',
    ADVERSE_ACTION: '악재 공시 대응',
    ADVERSE_FILING: '악재 공시',
    HELD_NEWS_TONE: '보유 종목 뉴스 판정 바뀜(참고 정보 — 러너 판단 · 주문과 무관)',
    EARNINGS_D1: '실적일 하루 전',
    LOT_REBASED: '자본 변동 반영',
    SELL_FILLED: '매도 체결',
    CANDIDATE_ARMED: '후보 진입 무장',
    CANDIDATE_DROPPED: '후보 탈락',
    SCENARIO_REVISED: '셋업 개정',
    LIST_WATCH_ADDED: '워치에 오름',
    LIST_PROMOTED: '오늘 후보로 승급',
    LIST_DEMOTED: '워치로 돌아감',
    LIST_DROPPED: '목록에서 빠짐',
    FILING: '공시',
    NEWS_TONE: '뉴스 판정 바뀜(호재 · 악재 · 중립)',
    NEAR_STOP: '손절선 근처',
    NEAR_STOP_CLEARED: '손절선 근처 벗어남',
  },
  /** 알림 단계(서버 `tier_code`, 우선순위 순). */
  alertTier: {
    HOLDING_PROTECTION: '보유 보호',
    HOLDING_EVENT: '보유 사건',
    CANDIDATE: '후보 · 워치',
    INTEREST: '관심 종목',
  },
  /** 알림 센터가 아직 싣지 않는 것과 그 까닭(서버 `gaps[].code`). */
  alertGap: {
    PRICE_LEVEL_C10: '가격 레벨 알림 — 관심 종목의 가격 레벨을 정하는 기준이 아직 없음',
    US_EARNINGS_SOURCE: '미장 실적일 알림 — 미장 실적 일정 파일(earnings_events)을 아직 읽지 못함',
  },
  /** 알림 시각이 무엇의 시각인가(서버 `at_basis`). */
  alertAtBasis: {
    ORDER_SUBMITTED: '주문 제출 시각',
    ORDER_REFUSED: '그날 그 매도가 처음 거부된 시각',
    FILL_OCCURRED: '체결 시각',
    PM_DECISION: '러너 관리 결정 시각',
    SCENARIO_READY: '후보 시나리오가 준비된 시각(워치에 오른 시각)',
    SESSION_CLOSE: '무장이 마지막으로 평가된 세션의 마감 시각(오늘 후보에서 워치로 내려온 시각)',
    LOT_NOTE: '러너가 로트 메모를 쓴 시각(손절 상향 결정)',
    CANDIDATE_CLOSED: '후보 종료 시각',
    RUNNER_TICK: '러너 틱 시각',
    RUNTIME_RECEIPT: '러너가 명령을 받아들여 기록한 시각',
    LOT_ACTION_APPLIED: '자본 변동 적용 시각',
    FILING_LISTED: '공시 목록에 처음 잡힌 시각(접수 시각은 목록에 없음)',
    FILING_ACCEPTED: 'SEC 접수 시각',
    SCHEDULE_DAY: '예정일 전날 0시(시장 현지)',
    BID_OBSERVED: '매수 1호가 관측 시각',
    FEED_READ: '알림 센터가 읽은 시각(호가 관측 시각을 읽지 못함)',
    NEWS_READ: '그 종목 뉴스를 수집한 시각(그 수집으로 판정이 바뀜)',
  },
  /** 알림 센터가 읽는 원천(서버 `sources[].name`). */
  alertSource: {
    runner_heartbeat: '러너 가동 신호',
    execution_orders: '주문 · 체결 원장',
    runtime_records: '러너 기록(관리 결정 · 후보)',
    runner_alerts: '러너 알림 기록(무장 · 시나리오 개정 · 거르개 건강 · 실거래 켜짐 · 꺼짐)',
    earnings_calendar: '실적 일정',
    interest_requests: '분석 · 리포트 요청 종목',
    dart_filings: 'DART 공시 목록',
    sec_filings: 'SEC 공시 목록',
    shadow_config: '배포 설정',
    sell_slots: '매도 자리(손절선 · 매수 1호가)',
    alert_mutes: '알림 끄기 기록',
    interest_list: '관심 목록',
    candidate_lists: '러너 목록 이동(워치 · 후보)',
    manage_records: '러너 관리 기록(TP1 절반 손절선)',
    lot_notes: '러너 로트 메모(본절 손절 이동)',
    company_news: '종목 뉴스 수집분(기사 제목 판정)',
    junk_filter: '잡주 거르개 판정 건강(러너)',
  },
  /** 알림 원천 상태(서버 `sources[].status` — 실적 일정은 보유 일정 축의 상태를 그대로). */
  alertSourceStatus: {
    OK: '읽음',
    MISSING: '파일 없음',
    UNREADABLE: '읽지 못함',
    NOT_CONFIGURED: '설정 없음',
    NOT_SERVING: '러너 미가동',
    NOT_APPLICABLE: '해당 없음',
    STALE: '오래됨',
    NOT_READY: '준비 전',
    UNAVAILABLE: '쓸 수 없음',
    DEGRADED: '일부만',
    PARTIAL: '일부만(덮지 못한 종목 있음)',
    ABSENT: '원천 없음',
    WARN: '주의',
    UNSTATED: '상태 코드 없음',
  },
  alertCause: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER) — 알림 줄의 관리 원인(PM 원인 코드) · 후보 종료 사유
  /** 알림 끄기 거부(데스크 끄기 원장 `ui.alert_mutes.v1`, C11 — 63ed43be9). */
  alertMuteRefusal: {
    ALERT_MUTE_TIER_PROTECTED: '보유 알림은 끌 수 없음',
    ALERT_MUTE_TIER_INVALID: '없는 알림 단계',
    ALERT_MUTE_SYMBOL_UNKNOWN: '종목 사전에 없는 종목',
    ALERT_MUTE_ALREADY: '이미 꺼져 있음',
    ALERT_UNMUTE_NOT_MUTED: '꺼져 있지 않음',
    ALERT_MUTE_TOO_MANY: '꺼 둔 알림이 너무 많음',
    ALERT_MUTE_LEDGER_UNAVAILABLE: '끄기 기록에 쓰지 못함',
    ALERT_MUTE_NO_OPERATOR: '운영자 확인 불가',
  },
  /** 관심 목록 쓰기 거부(데스크 관심 원장 `ui.interest_list.v1`, C10). */
  interestRefusal: {
    INTEREST_SYMBOL_UNKNOWN: '종목 사전에 없는 종목',
    INTEREST_ALREADY: '이미 관심 목록에 있음',
    INTEREST_NOT_IN_LIST: '관심 목록에 없음',
    INTEREST_TOO_MANY: '관심 종목이 한도(시장마다 200)를 넘음',
    INTEREST_RANK_INVALID: '순서가 지금 목록과 맞지 않음 — 다시 읽고 정함',
    INTEREST_LEDGER_UNAVAILABLE: '관심 목록 기록에 쓰지 못함',
    INTEREST_NO_OPERATOR: '운영자 확인 불가',
    INVALID_BODY: '요청 형식이 맞지 않음',
    INVALID_MARKET: '국장 · 미장만',
    RATE_LIMITED: '너무 자주 보냄 — 잠시 뒤',
  },
  /** 관심 목록 기록 상태(`ui.interest_list.v1` `ledger.status`). */
  interestLedgerStatus: { OK: '읽음', MISSING: '아직 없음(첫 넣기 때 생김)', UNREADABLE: '읽지 못함' },
  orderRefusal: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER) — 주문 문 · 미리보기 422/409 (DESK_ORDER_MARKET_REMOVED · PRICE_REQUIRED · CASH_UNKNOWN · CASH_STALE · SELLABLE_UNKNOWN · QTY_ZERO_AT_BASIS · DESK_ORDER_CONFIRM_REQUIRED …)
  /** 주문 수량 기준(미리보기 `qty_basis`). */
  orderQtyBasis: { SHARES: '주 수', AMOUNT: '금액', CASH_PCT: '가용 비율', RISK_R: 'R 기준' },
  /** 주문 가능 한도의 원천(미리보기 `sizing.capacity.source`). */
  orderCapacitySource: {
    LEDGER_CASH: '러너 장부의 묶이지 않은 현금(사전 검사 11)',
    EXECD_BROKER_CASH: '집행이 게시한 증권사 주문가능 현금',
    BOOK_HOLDING_LESS_WORKING_SELLS: '장부 보유 − 걸린 매도',
    BOOK_AND_TOSS_SELLABLE: '장부 보유 − 걸린 매도와 토스 판매가능 중 작은 값',
  },
  /** 수량을 깎은 상한(미리보기 `sizing.limits_applied[].code`). */
  orderLimitCap: { INSUFFICIENT_BUYING_POWER: '장부 현금 상한(사전 검사 11)', VENUE_ORDER_NOTIONAL_CAP: '실거래 주문당 금액 상한' },
  /** 매도 자리 상태(`ui.sell_slot.v1` — T2.5). */
  sellSlotState: { NONE: '없음 — 자리 비어 있음', TP_LIMIT: '익절 지정가', HUMAN_LIMIT: '정민님 지정가(시스템이 안 바꿈)', EXITING: '시스템 청산 진행 중', SWITCHING: '교체 중 — 취소 확인 대기' },
  sellSlotOrderKind: { TAKE_PROFIT: '익절 주문', TP2: 'TP2 익절 주문(이전 판이 남긴 것 — 지금은 TP2 에 닿아도 팔지 않음)', PERSON: '정민님 매도', SYSTEM_EXIT: '시스템 매도(손절 · 보호 · 줄이기 · 강한 저항대 익절)' },
  sellSlotVenueState: { WORKING: '걸려 있음', CANCELLING: '취소 중', UNRESOLVED: '확인 중' },
  sellSlotTpKind: { HUMAN_TP: '익절선', TP2: 'TP2 익절선(이전 판 서버)' },
  sellSlotTpStatus: { RESTING: '주문 걸림', WATCHING: '지켜봄', WAITING: '지켜봄', NEAR_STOP: '손절 가까움 — 거둠', FILLED: '체결' },
  sellSlotBandBasis: { ENTRY_ATR: '진입 때 일봉 ATR 기준', TOUCH_FALLBACK: '닿을 때만(진입 ATR 없음)' },
  sellSlotStopKind: { STRUCTURE: '구조 손절', TP1_HALF: 'TP1 절반 손절', LINE: '손절 줄' },
  sellSlotReason: {}, // 정본 = 사유 레지스트리(REGISTRY_OWNER) — DESK_TP_RESTS · _SLOT_TAKEN · _BID_UNKNOWN · _NEAR_STOP · _UNDER_BAND · _IN_BAND
  /** 기본 지정가의 호가 쪽(미리보기 `default_price.basis`). */
  orderQuoteBasis: { BEST_ASK: '매도 1호가', BEST_BID: '매수 1호가' },
  /** 기본 지정가의 원천(`default_price.source`). */
  orderPriceSource: { COLLECTOR_LIVE_QUOTE: '수집기 실시간 호가' },
  /** 손절까지 손실의 손절선 출처(`risk.stop.source`). */
  orderStopSource: { STOP_LINE: '신규 진입의 손절선', LOT_STRUCTURAL_STOP: '이 로트의 지금 손절(러너 장부)' },
  /** 손실 계산 수량의 출처(`risk.qty_source`). */
  orderQtySource: { QTY: '적은 수량', SIZING: '수량 기준으로 서버가 정함' },
  /** 손절까지 손실이 세는 것(`risk.scope`, 정민님 10-18 ③). */
  orderRiskScope: { ORDER: '이 주문', LOT_AFTER_ADD: '추가 뒤 로트 전체' },
  /** DESK-1018 C5 매크로 패널 칸(서버 `ui.macro_panel.v1` `cells[].id` — 수집기 feature id · lane id). */
  macroItem: {
    kr_rate_ktb_3y: '국고 3년',
    kr_rate_ktb_10y: '국고 10년',
    kr_rate_corp_aa_3y: '회사채 AA- 3년',
    kr_rate_corp_bbb_3y: '회사채 BBB- 3년',
    us_rate_ust_1m: '미 국채 1개월',
    us_rate_ust_2m: '미 국채 2개월',
    us_rate_ust_3m: '미 국채 3개월',
    us_rate_ust_4m: '미 국채 4개월',
    us_rate_ust_6m: '미 국채 6개월',
    us_rate_ust_1y: '미 국채 1년',
    us_rate_ust_2y: '미 국채 2년',
    us_rate_ust_3y: '미 국채 3년',
    us_rate_ust_5y: '미 국채 5년',
    us_rate_ust_7y: '미 국채 7년',
    us_rate_ust_10y: '미 국채 10년',
    us_rate_ust_20y: '미 국채 20년',
    us_rate_ust_30y: '미 국채 30년',
    us_rate_ust_2s10s: '미 국채 2–10년 차',
    kr_fx_fx_krw_ovrs_nmix_prpr: '원/달러',
    us_macro_usd_broad: '달러 광의지수',
    us_macro_usd_afe: '달러지수(선진국 통화)',
    us_macro_usd_eme: '달러지수(신흥국 통화)',
    us_macro_fx_eur: '유로(달러/유로)',
    us_macro_fx_jpy: '엔(엔/달러)',
    us_macro_fx_cny: '위안(위안/달러)',
    us_macro_fx_krw: '원(원/달러, 뉴욕 정오)',
    us_idx_vix_ovrs_nmix_prpr: 'VIX',
    kr_mkt_vkospi: 'VKOSPI',
    kr_opt_k200_put_call: 'K200 옵션 풋·콜 거래량 비율',
    us_macro_wti: 'WTI 현물',
    us_macro_brent: '브렌트 현물',
  },
  /** 매크로 패널 구획(서버 `sections[].id`). */
  macroSection: {
    RATES: '금리',
    FX: '환율 · 달러',
    VOLATILITY: '변동성',
    COMMODITIES: '원유',
    SECTOR_ETF: '섹터 ETF',
    KR_SECTOR: '국장 업종 지수',
  },
  /** 매크로 칸의 원천(서버 `cells[].source`). */
  macroSource: {
    BOK_ECOS: '한국은행 ECOS',
    US_TREASURY: '미 재무부 국채 수익률 곡선',
    KIS_OVERSEAS_DAILY: 'KIS 해외지수·환율 일별',
    FED_H10: '미 연준 H.10',
    KIS_INDEX_DAILY: 'KIS 업종 일별',
    KRX_OPENAPI: '한국거래소 통계정보',
    EIA: '미 에너지정보청(EIA)',
    KIS_OVERSEAS_D1: 'KIS 해외 일봉',
    KRX_DAILY: 'KRX 일봉',
  },
  /** 값이 오는 주기(서버 `cells[].cadence`). */
  macroCadence: {
    DAILY: '일별',
    WEEKLY_RELEASE: '주간 발표(값은 일별)',
    MONTHLY: '월별',
  },
  /** 칸 단위(서버 `cells[].unit` — 화면 표기만). */
  macroUnit: {
    PCT: '%',
    PCT_POINT: '%p',
    INDEX: '지수',
    RATIO: '배',
    PRICE: '가격',
    KRW_PER_USD: '원/달러',
    USD_PER_EUR: '달러/유로',
    JPY_PER_USD: '엔/달러',
    CNY_PER_USD: '위안/달러',
    USD_PER_BBL: '달러/배럴',
  },
  /** 낡음 판정 규칙(서버 `stale_rule` — 시장 맥락과 같은 판정). */
  macroStaleRule: {
    kr_daily: '국장 일 종가 — 오늘 전 마지막 세션의 종가인지',
    kr_session: '장중 값 — 장중 15분, 장 밖은 마지막 세션 마감값',
    kr_preopen: '장전 예상치 — 그날 정규장 시작 전까지',
    age: '36시간 지나면 낡음',
    us_weekly: '주간 발표 — 12일 지나면 낡음',
    behind_benchmark_lane: '같은 시장 기준 일봉(KOSPI · SPY)보다 늦으면 낡음',
  },
  /** 화면에서 뺀 매크로 항목(서버 `omitted[].items`). */
  macroOmittedItem: {
    VIX9D: 'VIX 9일',
    VIX3M: 'VIX 3개월',
    VIX6M: 'VIX 6개월',
    VVIX: 'VVIX',
    OVX: '원유 변동성(OVX)',
    GVZ: '금 변동성(GVZ)',
    CNN_FEAR_GREED: 'CNN 공포·탐욕',
    COPPER: '구리',
    BTC: '비트코인',
    GOLD: '금',
    SOX: '필라델피아 반도체(SOX)',
  },
  deskGap: {}, // 정본 = 사유 레지스트리 desk 소유(DESK_MACRO_* · DESK_FLOW_*) — 칸 옆 문장은 서버 `reason` 그대로
  /** DESK-1018 C6 장중 수급 블록 상태(서버 블록 `status`). */
  flowStatus: {
    LIVE: '장중',
    STALE: '멈춤',
    CLOSED: '장 마감 기록',
    NOT_READY: '준비 전',
    ERROR: '읽기 오류',
    NOT_STREAMED: '실시간 소켓 밖',
    NO_LADDER: '10단 없음',
    NOT_IN_MARKET: '시장 미지원',
    SOURCE_STOPPED: '원천 정지',
    NOT_IN_PANEL: '이 패널 밖',
  },
  /** 체결 주도 방향(투자자 유형 아님 — 서버 `side`). */
  flowSide: {
    BUY: '매수 주도',
    SELL: '매도 주도',
    NONE: '방향 없음',
  },
  /** 체결 방향을 읽은 방법(서버 `side_source`). */
  flowSideSource: {
    CCLD_DVSN: 'KRX 체결 구분 코드',
    BIVL_ASVL_DELTA: '매수·매도 누적 체결량 증분(방향 미검증)',
  },
  /** 대량체결 규칙(서버 `rule`). */
  flowPrintRule: {
    FLOOR: '금액 하한 이상',
    RELATIVE: '세션 평균 × 배수 이상',
  },
  /** 장중 수급 블록(서버 `gaps[].field` 머리). */
  flowBlock: {
    investor: '투자자 수급',
    strength: '체결강도',
    large_prints: '대량체결',
    depth: '호가 잔량',
    short_volume: '공매도량',
    'investor.program.amount': '프로그램 금액',
  },
  /** 스토리 항목(서버 `score_card.story.per_item[].id`, `story.rs` 항목 표). */
  storyItem: {
    earn_growth: '실적 성장(영업이익 전년 대비)',
    earn_surprise: '실적 서프라이즈',
    catalyst_filing: '호재 공시(최근 5세션)',
    news_tone: '뉴스 어조 — 최근 3일 호재·악재가 평소보다 많은 정도',
    theme_lead: '주도 테마 편입',
    smart_money_ud_ratio: '큰손 흐름 · 상승일 ÷ 하락일 거래량',
    smart_money_net_buy: '큰손 흐름 · 외국인 · 기관 순매수(미장 13F 보유 변화)',
    quality: '현금 품질 · 이익 수익률',
    insider_treasury: '자사주 매입 · 내부자 순매수',
    adverse_clear: '90일 악재 공시 없음',
  },
  /** 스토리 맥락(서버 `story.context`) — 플레이북 갈래별 항목 가중과 w. */
  storyContext: {
    BREAKOUT: '돌파 · 모멘텀',
    PULLBACK: '추세 눌림',
    REVERSAL: '반전 · 가치',
    EVENT: '이벤트',
  },
  /** 상태로 아는 스토리 항목의 상태(서버 `story.per_item[].state`). */
  storyState: {
    TURNAROUND: '적자에서 흑자로 전환',
    REVENUE_DOWN: '매출 감소 — 성장 점수 0.5 상한',
    NOT_IN_THEME: '어느 테마에도 없음',
  },
  /** 스토리 항목을 모르는 원인(서버 `story.per_item[].cause` — `story_inputs::STORY_CAUSES` · 러너 입력 · 점수기). */
  /** 관리 프로필(러너 TradeProfile). */
  tradeProfile: {
    DAY: '단타',
    SWING: '스윙',
  },
  /** 셋업 계열(러너 SetupFamily) — 계열 × 종목 등급 표가 프로필을 정한다. */
  setupFamily: {
    BREAKOUT: '돌파',
    PULLBACK: '눌림',
    ACCUMULATION: '매집',
    ADVERSE_ABSORB: '악재 소화',
  },
  /** 강한 저항대 판정(러너 BandJudged.verdict). */
  bandVerdict: {
    BREAKOUT: '돌파',
    REJECTION: '거부',
    UNCLEAR: '애매',
    AWAY: '띠에서 멀어짐',
    UNJUDGED: '판단 보류(확인 값을 못 읽음)',
    PENDING: '판단 중',
  },
  /** 판정을 확인한 근거. */
  bandBasis: {
    CVD: '실측 체결 흐름(CVD)',
    VOLUME: '거래량(앞 봉 평균 대비)',
    TOD_RVOL: '거래량(그 시간대 기대 대비)',
  },
  /** CVD(와 시간대 거래량)로 판정을 확인하지 못한 까닭(러너 코드 — 쉼표로 이어 옴). */
  bandWhy: {
    CVD_D1_NOT_READ: '일봉 판단 — 체결 흐름을 읽지 않음',
    CVD_FLOW_NOT_HANDED: '러너가 체결 흐름을 받지 않음',
    CVD_FLOW_UNREADABLE: '체결 흐름을 읽지 못함',
    CVD_NOT_SUBSCRIBED: '이 종목의 체결 흐름을 구독하지 않음',
    CVD_SIDE_APPROXIMATE: '체결 방향이 근사뿐(실측 아님)',
    CVD_SIDE_MIXED: '그 봉 안에 근사 방향 분이 섞임',
    CVD_COVERAGE_LOW: '체결 흐름이 봉 거래량을 다 덮지 못함',
  },
  /** 프로필을 정한 때. */
  profileSource: {
    FIRST_BAR: '진입 뒤 첫 판단 봉',
    LATE: '이전 판에서 연 로트 — 나중에 정함',
    HUMAN_LOT: '사람이 연 로트',
  },
  /** 재매수 지지의 출처. */
  rebuySupport: {
    SUPPORT_BAND: '지지 띠',
    PROTECTED_ZONE: '지킬 존',
  },
  /** 판단 봉. */
  barTf: {
    M15: '15분봉',
    H1: '1시간봉',
    D1: '일봉',
  },
  /** 토스 진입 검토의 진입 방식(`toss_account_ledger.classify_entry_style` — 근거 영수증 태그). */
  entryStyle: {
    PLANNED: '계획 진입',
    IMPULSIVE: '계획 밖 진입',
    UNKNOWN: '진입 근거 확인 안 됨',
  },
  storyCause: {
    NO_STATEMENT: '재무제표 없음',
    PERIOD_BASE_MISSING: '전년 같은 기간 재무 없음',
    INPUT_MISSING: '계산에 필요한 값 없음',
    CURRENCY_CHANGE: '두 기간의 통화가 다름',
    BASE_NOT_POSITIVE: '전년 값이 0 이하라 전년 대비가 정의되지 않음',
    NO_CONSENSUS_SOURCE: '컨센서스 원천 없음',
    NO_SURPRISE_ROW: '서프라이즈 행 없음',
    SURPRISE_STALE: '실적 발표가 기한보다 오래됨',
    ESTIMATE_ZERO: '추정치가 0',
    SOURCE_NOT_ACTIVE: '원천 수집이 꺼져 있음',
    WINDOW_SHORT: '원천이 기간 안에서 시작 — 기간 부족',
    NOT_IN_COVERAGE: '원천의 대상 종목 밖',
    READ_STALE: '원천 읽기가 오래됨',
    READ_GAP: '원천 읽기에 빈 날이 있음',
    NEWS_COUNT_HISTORY_SHORT: '뉴스 일 건수 이력이 63일 미만',
    BASE_ZERO: '기준 기간 건수가 0',
    NOT_IN_THEME: '어느 테마에도 없음',
    BASKET_RETURN_UNKNOWN: '테마 바스켓 수익률을 계산하지 못함',
    FLOW_NOT_INGESTED: '수급 원천이 적재되지 않음',
    FLOW_SESSION_NOT_COVERED: '수급 자료가 그 세션을 덮지 않음',
    ADV_UNKNOWN: '평균 거래대금 없음',
    D1_HISTORY_SHORT: '일봉 이력 부족',
    SERIES_CUT: '시계열이 끊김',
    NO_BAR: '봉 없음',
    NO_DOWN_VOLUME: '하락일 거래량이 없어 비율이 정의되지 않음',
    NO_MARKET_WIDE_SOURCE: '시장 전체를 덮는 원천 없음',
    SESSIONS_SHORT: '세션 수 부족',
    ESTIMATE_HISTORY_SHORT: '추정치 이력이 실적 발표 뒤에 시작',
    OUT_OF_SCOPE: '수집 대상 종목 밖',
    SEC_FILER_NOT_READ: '공시 제출자를 아직 읽지 않음(SEC)',
    SEC_LIST_WINDOW_SHORT: '공시 목록 기간 부족(SEC)',
    SEC_FILER_READ_STALE: '공시 제출자 읽기가 오래됨(SEC)',
    INSIDER_KIND_UNSPLIT: '내부자 변동이 매수 · 매도로 나뉘지 않음',
    NEWS_TONE_HISTORY_SHORT: '뉴스 어조 이력 부족',
    NEWS_ITEMS_PAST_TERMS_WINDOW: '보관 기한이 지난 뉴스 날짜까지 거슬러 감',
    STORY_NOT_SUPPLIED: '러너가 이 종목의 스토리 입력을 받지 않음',
    STORY_RUN_STALE: '스토리 계산 회차가 오래됨',
    // 종목 등급 없음의 원인(T1 프로필 — `stock_grade_unjudged__<원인>` · 관리 칸 grade_cause).
    STORY_COVERAGE_LOW: '스토리 항목을 아는 비율이 낮아 등급을 매기지 않음',
    STORY_NO_KNOWN_ITEM: '아는 스토리 항목이 하나도 없음',
    HUMAN_LOT: '사람이 연 로트 — 등급으로 관리하지 않음',
    CALENDAR_NOT_SUPPLIED: '시장 달력이 주어지지 않음',
    FEATURES_NO_LAKE: '특성 저장소 없음',
    SYMBOL_UNRESOLVED: '종목 코드를 풀지 못함',
    STORY_NOT_KNOWABLE: '그 시각에 알 수 있는 스토리 회차 없음',
    STORY_SESSION_UNREADABLE: '스토리 회차의 세션을 읽지 못함',
    ROW_ABSENT: '그 항목 행 없음',
    NO_PRODUCER: '아직 계산하는 생산자 없음',
    NON_FINITE: '값이 유한한 수가 아님',
    // 스토리 회차 행의 원인(`stock_analysis::story_inputs::run_value` — MISSING 행에 원인 행이 없음).
    CAUSE_NOT_IN_RUN: '판정 회차에 원인 기록 없음',
    DUPLICATE: '같은 항목이 두 번 옴',
  },
  /** 후보 장부의 단계(서버 `stage`) — 관찰 → 후보 → AI 선정 → 진입 대기 → 신호 → 주문 → 보유, 곁가지 셋. */
  ledgerStage: {
    OBSERVE: '관찰',
    CANDIDATE: '후보',
    AI_SELECTED: 'AI 선정',
    ENTRY_WAIT: '진입 대기',
    SIGNAL: '신호',
    ORDER: '주문',
    HELD: '보유',
    AI_WATCH: 'AI 관심',
    AI_REJECT: 'AI 제외',
    GATE_REFUSED: '관문 막힘',
  },
  /** AI 최종 등급(`ai_selection.v1` final_grade) — 화면 이름(DESK-1101-RUN I-3). */
  aiGrade: {
    FINAL: '최종 후보',
    WATCH: '관심',
    REJECT: '제외',
  },
  /** 자동매매 › 후보 목록의 AI 판정 열(L-5, 정민님 11-03 — 서버 `ai_verdict`): 최종 · 관심 · 반려 · 규칙 진입(AI 판정 없이 러너 규칙) · 없음. */
  aiVerdict: {
    FINAL: '최종',
    WATCH: '관심',
    REJECT: '반려',
    RULE: '규칙',
    NONE: '없음',
  },
  /** AI 확신도(프롬프트가 뜻을 정의 — 높음 = 추세 · 구조 · 수급 · 재료가 같은 방향, 반대 근거 약함). */
  aiConfidence: {
    HIGH: '높음',
    MEDIUM: '중간',
    LOW: '낮음',
  },
  /** AI 판단이 봇(셋업 · 카드 · 종목 등급)과 같은지. */
  aiAgreement: {
    AGREE: '봇과 같은 판단',
    PARTIAL: '봇과 일부 다름',
    DISAGREE: '봇과 반대',
  },
  /** AI 가 본 보유 기간. */
  aiHorizon: {
    INTRADAY: '당일',
    SWING_SHORT: '짧은 스윙(며칠)',
    SWING: '스윙(1–3주)',
    POSITION: '중기 보유',
  },
  /** AI 가 짚은 일정 위험의 종류. */
  aiEventKind: {
    EARNINGS: '실적 발표',
    DIVIDEND: '배당',
    RIGHTS: '권리락 · 증자',
    DISCLOSURE: '공시',
    OTHER: '일정',
  },
  /** AI 시장 판독 국면. */
  aiRegime: {
    RISK_ON: '위험 선호',
    NEUTRAL: '중립',
    RISK_OFF: '위험 회피',
  },
};

/**
 * §22 운영 명령의 한 줄 영향(단추 아래 · 확인 2단의 영향 요약) — 러너 코드의 실제 동작을 옮긴 설명문이지 판정이 아니다
 * (stock-runtime `human::effect` · stock-host `service/durable/control.rs apply_human` · supervisor `follow_runtime` ·
 * STRATEGY §8 kill = 보호 청산은 게이트 밖). 허용 여부·사유·주의는 서버 값(`allowed`·`blank_reason`·`notice`)만 쓴다.
 */
export const COMMAND_EFFECT: Readonly<Record<string, string>> = {
  PAUSE_NEW_RISK: '새 진입만 멈춘다 · 보유 관리·보호 청산은 계속',
  RESUME_NEW_RISK: '신규 진입 재개 — 보유 관리는 계속 · 하루 손실 한도 정지도 이것으로 받아들인다',
  KILL_RELEASE: '긴급 차단(킬)만 풀린다 — 일시정지는 남는다(자동매매 ON 은 킬 해제 뒤 재개까지 보낸다)',
  REQUEST_RECONCILE: '실행기(execd)에 장부 대사를 요청 · 주문 없음 · 매매 상태는 그대로',
  DRAIN: '새 진입을 멈추고 정리한 뒤 봇을 내린다 · 다시 켜기는 커맨더 센터',
  STOP: '정상 종료와 같은 정리 뒤 봇 프로세스까지 모두 내린다(즉시 끊기 아님) · 다시 켜기는 커맨더 센터',
  LIVE_ENABLE: '이 계좌로 자동매매 실주문이 나간다 · 끌 때까지, 재시작에도 켜진 채 남는다 · 실거래 계좌 선언(시드 · 상한)이 바뀌면 다시 켜야 한다',
  LIVE_DISABLE: '이 계좌의 신규 위험을 멈춘다 · 보유의 보호 매도는 계속 · 화면의 revision 이 바뀌어도 통과(위험 축소)',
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
  // 러너 전략 id = 패키지 이름(S03S_… · S12_STRUCTURE_PULLBACK …) — 패키지 사전에서.
  strategy: ['setupPlaybook'],
  // 러너 플레이북 id(S04 · S11 …) — 셋업 플레이북 · 전략 사전에서.
  playbook: ['setupPlaybook', 'strategy'],
};

/** `코드:꼬리` 의 꼬리를 옮길 사전 — 경보 꼬리는 구획 이름(`FALLBACK_IN_USE:watchlist` → "… · 관심종목"). */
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
  commandBlock: ['desk'],
  epsReason: ['desk'],
  gateNotPreviewed: ['desk', 'position'],
  measureCause: ['desk'],
  noTrade: ['no_trade', 'entry'],
  paperReason: ['exec'],
  planAgainst: ['desk', 'scenario', 'exit'],
  planStarter: ['desk'],
  rejectReason: ['desk', 'no_trade'],
  runnerGateNotJudged: ['desk'],
  runnerLevelsBlank: ['desk'],
  runnerPaperReason: ['exec'],
  scenarioGate: ['scenario'],
  scenarioVerdict: ['desk', 'scenario'],
  setupAbsentCause: ['feature'],
  terminal: ['candidate', 'scenario', 'exit'],
  unknownSource: ['desk'],
  verdict: ['desk'],
  zoneAdd: ['zone'],
  zoneNoted: ['zone'],
  gateCondition: ['gate', 'desk', 'arbitration'],
  tapeReason: ['feature'],
  exitClass: ['exit', 'desk', 'pm'],
  funnelDrop: ['candidate', 'scenario', 'exit'],
  deskPatternCause: ['desk', 'scenario', 'report'],
  entryArmReason: ['pm', 'desk', 'candidate'],
  runnerObsCode: ['gate', 'universe', 'pm'],
  setupEligibility: ['desk', 'feature'],
  alertCause: ['pm', 'exit', 'candidate', 'scenario', 'desk'],
  deskGap: ['desk'],
  orderRefusal: ['desk', 'exec', 'ops'],
  sellSlotReason: ['desk'],
};

/**
 * 공시 문장 발견의 분류 코드 → 말(`filingFindingCategory`). 해소 · 부정된 문장은 생산자가 `<범주>_resolved` 로 적으므로 범주의 말 뒤에
 * "해소 · 부정 문장"을 붙인다. 모르는 코드는 원문 그대로 `known: false`.
 */
export function findingCategoryTerm(code: string): Term {
  const resolved = code.endsWith('_resolved');
  const base = term('filingFindingCategory', resolved ? code.slice(0, -'_resolved'.length) : code);
  if (base === null || !base.known) return { text: code, code, known: false };
  return { text: resolved ? `${base.text} — 해소 · 부정 문장` : base.text, code, known: true };
}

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

/**
 * 용어집에 없는 코드의 화면 말(FIX-1025 E13 — 사용자 화면에 코드 글자를 보이지 않는다). 코드는 개발자 콘솔에 한 번 남겨 사전에
 * 더할 수 있게 한다.
 */
export const UNKNOWN_TERM = '설명이 아직 없는 값';
const warnedUnknown = new Set<string>();

/** 코드 모양(영문 · 숫자 · 기호만, 빈칸 없음) — 아니면 이미 사람 말(서버 한국어 사유 등)이라 그대로 보인다. */
const CODE_SHAPE = /^[A-Za-z0-9_:.@/+-]+$/;

/** 사전에 없는 코드 → `UNKNOWN_TERM`(콘솔에 도메인 · 코드를 한 번). 코드 모양이 아닌 글(한국어 문장)은 그대로. */
export function unknownTerm(domain: string, code: string): string {
  if (!CODE_SHAPE.test(code)) return code;
  const key = `${domain}:${code}`;
  if (!warnedUnknown.has(key)) {
    warnedUnknown.add(key);
    console.warn('[desk] 용어집에 없는 코드', domain, code);
  }
  return UNKNOWN_TERM;
}

/** 코드 → 화면 글자(없으면 `empty`, 사전에 없으면 `UNKNOWN_TERM`). 문장 조립에 쓴다 — 코드 글자는 내지 않는다. */
/** 원천 이름(사건 · 기사 `source.name`) — 사전에 있으면 화면 말, 없으면 서버 이름 그대로(뜻 모를 코드가 아니라 고유 이름이라). */
export function sourceName(name: string | null | undefined): string | null {
  if (!name) return null;
  return term('source', name)?.known ? say('source', name) : name;
}

export function say(domain: Domain, code: string | null | undefined, empty = '—'): string {
  const t = term(domain, code);
  if (t === null) return empty;
  return t.known ? t.text : unknownTerm(domain, t.code);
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

