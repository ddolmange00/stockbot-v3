/**
 * 생산자 코드 → 화면 말(표현 전용 사전) — plan/UI.md §15 화면 규칙 "코드는 자연어로"(2026-09-24 대표님 "코드 언어를 그대로
 * 내뱉는데 … 자연어 매칭을 시켜서 보여줘야지").
 *
 * 값·판정을 새로 만들지 않는다: 생산자가 정한 코드를 한국어 이름으로 옮길 뿐이다. 어휘는 실데이터 응답(§15 조회 모델 전부)에서
 * 실제로 나온 코드만 담았다. 사전에 없는 코드는 원문 그대로(`known: false`) — 화면은 원 코드를 흐린 고정폭으로 보이고
 * "번역 없음" 툴팁을 단다(숨기지 않는다). 세션 이름은 format.ts `sessionLabel`, 사건 유형은 EventLine `EVENT_TYPE_LABEL` 이 정본이다.
 */

export type Domain =
  | 'status'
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
  | 'reportKey';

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
    OBSERVE_ONLY: '관찰 전용',
    CONTEXT_ONLY: '참고 전용',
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
    UNOBSERVED: '반응 관측 안 됨',
  },
  reaction: {
    T30M_OBSERVED: '발표 뒤 30분 관측',
    UNOBSERVED: '관측 안 됨',
  },
  document: {
    PARSED: '본문 읽음',
    METADATA: '목록 정보만',
    NOT_REQUESTED: '본문 요청 안 함',
    PENDING: '본문 대기',
    FETCH_FAILED: '본문 받기 실패',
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
  },
  capability: {
    DISABLED: '주문 불가',
    SHADOW_READ_ONLY: '섀도 — 읽기 전용',
  },
  alert: {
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
  },
  source: {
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
  axis: {
    SUPPORT_CONFLUENCE: '지지 합류',
    SCREENER_HIT: '스크리너 적중',
    CANDIDATE_TYPES: '후보 유형',
    PLAYBOOK_SCORE: '플레이북 점수',
    LEADERSHIP: '주도주',
  },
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
export function term(domain: Domain, code: string | null | undefined): Term | null {
  if (code === null || code === undefined || code === '') return null;
  const [head, ...rest] = code.split(':');
  const dict = DICT[domain];
  if (!Object.hasOwn(dict, head)) return { text: code, code, known: false };
  const tail = rest.join(':');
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
  return t.known ? `원 코드 ${t.code}` : `번역 없음 — 생산자 원 코드 ${t.code}`;
}
