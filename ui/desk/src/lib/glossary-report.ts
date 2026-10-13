/**
 * 기업 리포트(`ui.company_report.v1`, plan/impl/COMPANY-REPORT.md §1·§1-1·§3·§6) 화면 말 — 생산자 코드를 한국어로 옮기는 사전.
 *
 * - 값·판정을 만들지 않는다: 워커·묶음 빌더·검사기·대기열이 정한 코드를 이름으로 옮길 뿐이다. 어휘는 지금 코드에서 실제로 나오는
 *   것만 담았다(stock-analysis `report::contract`·`report::layout`·`valuation`, stock-host `report::bundle`·`report::queue`·
 *   `report::worker`·`surface_http::company_report`·`command::check_headers`, stock-strategy `disclosure` 범주, 예시 문서 2개).
 * - 사전에 없는 코드는 원문 그대로 `known: false` — 화면은 흐린 고정폭 원문 + "용어집에 아직 없는 코드" 툴팁(glossary.ts 와 같은 규칙,
 *   숨기지 않는다). 이유 코드 레지스트리가 생기면 이 사전은 그 생성물로 바뀐다 — glossary.ts 와 섞지 않는다(셋업 코드만 그쪽을 읽는다).
 */
import { kstHm } from './format';
import { term, type Domain } from './glossary';

export type ReportVocab =
  | 'check'
  | 'checkShort'
  | 'checkStatus'
  | 'state'
  | 'engine'
  | 'budget'
  | 'refresh'
  | 'refreshKind'
  | 'grade'
  | 'gradeMeaning'
  | 'role'
  | 'horizon'
  | 'stance'
  | 'kind'
  | 'unit'
  | 'cellKind'
  | 'answer'
  | 'input'
  | 'inputStatus'
  | 'section'
  | 'scenario'
  | 'category'
  | 'value'
  | 'model'
  | 'cause';

const DICT: Record<ReportVocab, Readonly<Record<string, string>>> = {
  /** 문장 검사 코드(§3-2, `CheckCode` 8개) — 문장으로(툴팁·실패 머리). */
  check: {
    PASS: '통과',
    EVIDENCE_MISSING: '근거 없이 쓴 문장',
    EVIDENCE_UNREGISTERED: '자료 묶음에 없는 근거를 인용',
    NUMBER_UNITLESS: '단위 없는 숫자',
    NUMBER_UNSOURCED: '인용 근거에 없는 숫자',
    NUMBER_MISMATCH: '근거 값과 다른 숫자',
    ATTRIBUTION: '이해관계 출처를 인용 표시 없이 씀',
    UNAVAILABLE_WITH_NUMBER: '확인 불가 문장에 숫자',
  },
  /** 같은 코드의 짧은 말 — 실패 머리 한 칸. */
  checkShort: {
    PASS: '통과',
    EVIDENCE_MISSING: '근거 없음',
    EVIDENCE_UNREGISTERED: '없는 근거 인용',
    NUMBER_UNITLESS: '단위 없는 숫자',
    NUMBER_UNSOURCED: '출처 없는 숫자',
    NUMBER_MISMATCH: '숫자 불일치',
    ATTRIBUTION: '인용 표시 없음',
    UNAVAILABLE_WITH_NUMBER: '확인 불가에 숫자',
  },
  checkStatus: {
    PASS: '전 문장 통과',
    PARTIAL: '일부 문장 검증 실패',
  },
  /** 대기열 상태(`report_requests.v1`) — 앞 다섯이 진행 중. */
  state: {
    QUEUED: '대기',
    BUNDLING: '자료 묶는 중',
    WRITING: '작성 중',
    CHECKING: '문장 검사 중',
    REWRITING: '실패 문장 고쳐 쓰는 중',
    DONE: '완료',
    FAILED: '실패',
    EXPIRED: '만료',
  },
  /** 워커가 확인한 엔진 상태(`worker.engine_status`). */
  engine: {
    CONFIGURED: '엔진 연결됨',
    NOT_CONFIGURED: '엔진 키 없음',
    AUTH_FAILED: '엔진 인증 실패',
    UNKNOWN_YET: '엔진 상태 아직 모름',
  },
  budget: {
    OK: '예산 남음',
    EXHAUSTED: '오늘 예산 소진',
    UNKNOWN_YET: '예산 상한 아직 모름',
  },
  refresh: {
    CURRENT: '최신',
    REFRESHABLE: '갱신 가능',
  },
  /** 갱신 사유의 종류(제목으로 실적 공시를 가림 — `sources::filings_after`). */
  refreshKind: {
    DISCLOSURE: '공시',
    EARNINGS: '실적 공시',
  },
  /** 근거 등급(§2, ValueUp 증거 정책) — 칩의 글자. */
  grade: {
    A: 'A',
    B: 'B',
    C: 'C',
    D: 'D',
  },
  /** 등급의 뜻 — 툴팁과 펼친 줄. */
  gradeMeaning: {
    A: '1차 공식 자료(공시·거래소·공시 재무에서 코드가 계산한 값)',
    B: '신뢰 2차 자료(컨센서스·허용 목록 언론·데이터 제공사)',
    C: '이해관계 출처(분쟁 당사자·옹호 단체·공매도 리서치)',
    D: '우리 가정(밸류에이션 가정 표)',
  },
  role: {
    VIEW: '의견',
    POINT: '핵심 포인트',
    BODY: '본문',
  },
  horizon: {
    SHORT: '단기',
    MID: '중기',
    LONG: '장기',
  },
  /** 표지 VIEW 문장의 관점(`Stance::phrase` 와 같은 말) — LLM 의견, 봇 판단 아님. */
  stance: {
    POSITIVE: '매수 관점',
    NEUTRAL: '관망',
    NEGATIVE: '비중 축소 관점',
  },
  kind: {
    FACT: '사실',
    ASSUMPTION: '가정',
    OPINION: '의견',
    UNAVAILABLE: '확인 불가',
  },
  unit: {
    KRW: '원',
    USD: '달러',
    pct: '%',
    pp: '%p',
    bp: 'bp',
    multiple: '배',
    shares: '주',
    count: '건',
    days: '일',
    text: '글',
    date: '날짜',
  },
  /** 배치의 칸 종류(`layout::CellKind`) — 단위 불일치 툴팁. */
  cellKind: {
    money: '금액',
    per_share: '주당 금액',
    pct: '%',
    pp: '%p',
    bp: 'bp',
    multiple: '배수',
    shares: '주식 수',
    count: '개수',
    days: '일수',
    text: '글',
    date: '날짜',
  },
  answer: {
    CREATED: '새 요청',
    MERGED: '진행 중인 요청에 합침',
  },
  /** 묶음 입력(§2 표) — "○ {입력} 없음" 줄. */
  input: {
    profile: '기업 개요',
    quote: '시세',
    financials_annual: '연간 재무',
    financials_quarterly: '분기 재무',
    statements: '재무제표 전 계정',
    consensus: '컨센서스',
    valuation: '밸류에이션 계산',
    valuation_history: '배수 이력',
    peers: '피어 배수',
    segments: '부문별 실적',
    relations: '고객·공급사 관계',
    ownership: '지분·내부자 거래',
    dividends: '배당',
    dilution: '희석·오버행',
    flows: '투자자별 수급',
    shorting: '공매도·대차·신용',
    chart: '차트 패턴',
    sector: '섹터 지수',
    calendar: '이벤트 일정',
    risk_factors: '위험 요인 원문',
    disclosures: '공시',
    news: '뉴스',
  },
  inputStatus: {
    OK: '있음',
    MISSING: '없음',
  },
  /** 절(`contract::SECTIONS`) — 제목은 문서가 들고 오지만 문서 밖에서 절을 부를 때. */
  section: {
    cover: '투자 요약',
    earnings: '실적',
    statements: '재무제표 요약',
    business: '사업',
    valuation: '밸류에이션',
    shareholder: '주주환원·지배구조',
    dilution: '희석·오버행',
    market: '수급·시장',
    calendar: '이벤트 달력',
    risks: '리스크',
  },
  /** 시나리오 열(`layout::fixed_columns` Scenarios 의 말 그대로). */
  scenario: {
    bear: '약세',
    base: '기본',
    bull: '강세',
  },
  /** 공시 커널 범주(stock-strategy `disclosure::CATEGORIES` 15개 + 합병·상장 판별 4개) — `risk_disclosures` 분류 칸. */
  category: {
    audit_rejection: '감사의견 거절·부적정',
    embezzlement: '횡령·배임',
    delisting: '상장폐지·관리종목',
    bankruptcy: '부도·회생',
    trading_halt: '거래정지',
    capital_reduction: '감자·주식병합',
    unfaithful_disclosure: '불성실공시',
    rights_issue: '유상증자',
    dilutive_bond: '전환사채·신주인수권부사채 발행',
    ownership_change: '대량보유·최대주주 변경',
    inquiry: '조회공시',
    litigation: '소송·가처분',
    major_contract: '단일판매·공급계약',
    treasury_acquire: '자기주식 취득',
    free_share: '무상증자',
    listing_notice_unjudged: '상장 통지(상폐·이전 미판별)',
    delisting_merger: '현금 합병에 따른 상장폐지',
    corporate_action_unfollowed: '주식 전환 합병(추적 불가)',
    merger_halt: '합병 심사 중 거래정지',
  },
  /** 글 칸(셋업·봉 단위 등)에 섞여 오는 짧은 코드. */
  value: {
    D1: '일봉',
    W1: '주봉',
    M1: '1분봉',
    M5: '5분봉',
    M15: '15분봉',
    TTM: '최근 4분기 합',
  },
  /** 모델 id → 이름(값은 워커 설정 그대로 — 모르는 모델은 원문). */
  model: {
    'claude-sonnet-5-5': 'Claude Sonnet 5.5',
    'claude-opus-5-5': 'Claude Opus 5.5',
    'claude-sonnet-5': 'Claude Sonnet 5',
  },
  /** 원인 코드 — 요청 실패·엔진·워커·리포트 공백·요청 거절, 묶음 표·칸·입력의 빈칸. 짧은 말(세부는 생산자 원문 툴팁). */
  cause: {
    // 리포트 공백 · 워커(surface_http::company_report)
    REPORT_NONE: '아직 리포트 없음',
    REPORT_NOT_FOUND: '고른 판의 리포트 없음',
    REPORT_STORE_UNREADABLE: '리포트 저장소를 읽지 못함',
    REPORT_UNREADABLE: '저장된 리포트를 읽지 못함',
    REPORT_WORKER_NEVER_RAN: '리포트 작성기가 아직 한 번도 돌지 않음',
    REPORT_WORKER_SILENT: '리포트 작성기가 응답 없음',
    // 요청 실패(worker · engine, §3-3)
    REPORT_ENGINE_NOT_CONFIGURED: '리포트 엔진 키가 설정되지 않음',
    REPORT_ENGINE_AUTH_FAILED: '리포트 엔진 키가 거부됨',
    REPORT_ENGINE_FORBIDDEN: '리포트 엔진 접근이 막힘',
    REPORT_BILLING: '결제 문제로 호출이 거부됨',
    REPORT_RATE_LIMITED: '엔진 호출 속도 제한',
    REPORT_SPEND_LIMIT: '엔진 계정 지출 한도 도달',
    REPORT_OVERLOADED: '엔진 서버 과부하',
    REPORT_API_REJECTED: '엔진이 요청을 거부함',
    REPORT_API_ERROR: '엔진 서버 오류',
    REPORT_API_UNREACHABLE: '엔진에 닿지 못함(연결·시간 초과·응답 끊김)',
    REPORT_OUTPUT_TRUNCATED: '출력이 길이 한도에서 잘림',
    REPORT_OUTPUT_REFUSED: '모델이 작성을 거절함',
    REPORT_OUTPUT_INVALID: '출력 형식이 계약과 다름',
    REPORT_BUNDLE_FAILED: '자료 묶음을 만들지 못함',
    REPORT_BUDGET_EXHAUSTED: '오늘 예산이 모자람',
    REPORT_STORE_FAILED: '리포트를 저장하지 못함',
    REPORT_EXPIRED: '처리되지 않고 만료됨',
    // 요청 거절(POST — company_report.rs · command::check_headers) · 화면 요청 계층(http.ts)
    RATE_LIMITED: '요청이 너무 잦음',
    QUEUE_FULL: '대기열이 가득 참',
    QUEUE_UNAVAILABLE: '대기열을 열지 못함',
    BODY_TOO_LARGE: '요청 본문이 너무 큼',
    INVALID_BODY: '요청 형식이 맞지 않음',
    INVALID_SYMBOL: '종목 표기가 맞지 않음',
    INVALID_QUERY: '조회 형식이 맞지 않음',
    INVALID_REPORT_ID: '리포트 판 id 형식이 맞지 않음',
    COMPANY_REPORT_RETRY: '리포트 상태를 잠시 읽지 못함',
    COMPANY_REPORT_TASK_FAILED: '리포트 상태 작업 실패',
    TOKEN_REFUSED: '요청 토큰이 맞지 않음 — 새로 고친 뒤 다시',
    ORIGIN_REFUSED: '요청 출처가 데스크가 아님',
    HOST_NOT_LOOPBACK: '데스크 주소가 아님',
    CONTENT_TYPE_REFUSED: '요청 형식이 JSON 이 아님',
    TIMEOUT: '응답 시간 초과',
    NETWORK: '데스크 서버에 연결되지 않음',
    CONTRACT: '응답을 화면이 읽지 못함',
    // 공시 요지 상태(설계 2026-10-14-report-gaps-design §G11) · 배수 정의(§G4)
    DIGEST_PRODUCER_IDLE: '공시 요지 작업이 주기를 넘겨 멈춤',
    DIGEST_LLM_UNAVAILABLE: '공시 요지 모델을 쓸 수 없음',
    DIGEST_PAUSED: '공시 요지 작업 정지',
    FEATURE_UNDEFINED: '정의되지 않는 값(분모가 0 이하)',
    // 배치(report::layout)
    LAYOUT_NOT_BUILT: '빌더가 아직 채우지 않음',
    NOT_APPLICABLE: '해당 없음',
    PRIOR_PERIOD_MISSING: '비교할 전기 값 없음',
    NOT_STATED: '자료에 없음',
    NOT_ARMED: '셋업이 서지 않아 가격 없음',
    SHARE_NOT_STATED: '비중 미기재',
    // 화면이 붙이는 원인(ReportTable — 칸이 열보다 적은 표 행; 배치 계약 위반을 숨기지 않는다)
    CELL_ABSENT: '칸 없음',
    // 생산 전(§4 새 생산자)
    STATEMENTS_NOT_PRODUCED: '전 계정 재무제표 생산 전',
    STATEMENT_LINE_NOT_PRODUCED: '재무제표 항목 생산 전',
    SEGMENTS_NOT_PRODUCED: '부문별 실적 생산 전',
    RELATIONS_NOT_PRODUCED: '고객·공급사 관계 생산 전',
    OWNERSHIP_LEDGER_NOT_PRODUCED: '지분·내부자 원장 생산 전',
    DILUTION_NOT_PRODUCED: '희석 원장 생산 전',
    DILUTION_LEDGER_NOT_PRODUCED: '희석 원장 생산 전',
    LOCKUP_NOT_PRODUCED: '보호예수 일정 생산 전',
    RISK_FACTORS_NOT_PRODUCED: '위험 요인 원문 생산 전',
    CONSENSUS_HISTORY_NOT_PRODUCED: '전망치 수정 이력 생산 전',
    SURPRISE_NOT_PRODUCED: '서프라이즈 이력 생산 전',
    FOREIGN_LIMIT_NOT_PRODUCED: '외국인 한도 소진율 생산 전',
    EBITDA_NOT_PRODUCED: 'EBITDA 생산 전',
    // 묶음 입력 · 칸(report::bundle)
    AMOUNT_NOT_STATED: '주당 금액 미공시',
    ASSUMPTION_MISSING: '가정 값 없음',
    BAND_SHORT_HISTORY: '배수 밴드 이력 부족',
    BARS_MISSING: '일봉 없음',
    BARS_SHORT: '일봉 부족',
    BARS_UNREADABLE: '일봉을 읽지 못함',
    BETA_FLAT_MARKET: '지수 변동이 없어 베타 계산 불가',
    BETA_INDEX_MISSING: '베타 기준 지수 없음',
    BETA_SHORT_HISTORY: '베타 계산 이력 부족',
    CONSENSUS_MISSING: '컨센서스 없음',
    COST_OF_DEBT_MISSING: '타인자본비용 없음',
    COST_OF_EQUITY_MISSING: '자기자본비용 없음',
    CREDIT_MISSING: '신용 잔고 없음',
    DATE_OUT_OF_RANGE: '날짜가 범위 밖',
    DCF_FCFF_NOT_POSITIVE: '기준 잉여현금흐름이 0 이하',
    DCF_INPUT_MISSING: 'DCF 입력 부족',
    DCF_NO_SHARES: '주식 수 없음',
    DCF_WACC_NOT_ABOVE_GROWTH: 'WACC 가 영구성장률 이하',
    DEEP_ANALYSIS_MISSING: '저장 분석 없음 — 종목분석 요청이 먼저',
    DEEP_ANALYSIS_UNREADABLE: '저장 분석을 읽지 못함',
    DENOMINATOR_ZERO: '분모가 0',
    DESK_PATTERN_CALENDAR_UNREADABLE: '차트 패턴 거래일 달력을 읽지 못함',
    DESK_PATTERN_NOT_CONFIGURED: '차트 패턴 배포 경로 없음',
    DESK_PATTERN_PACKAGES_UNREADABLE: '차트 패턴 패키지를 읽지 못함',
    DILUTION_EMPTY: '희석 사건 없음',
    DISCLOSURES_EMPTY: '공시 없음',
    DIVIDEND_ROWS_NOT_USABLE: '쓸 수 있는 배당 기록 없음',
    DIVIDENDS_UNREADABLE: '배당 기록을 읽지 못함',
    EARNINGS_DATE_MISSING: '실적 발표일 없음',
    FIELD_NOT_FILED: '공시에 없음',
    FLOWS_EMPTY: '수급 기록 없음',
    FLOWS_SHORT: '수급 기록 부족',
    GOVERNANCE_EMPTY: '지배구조 기록 없음',
    GROWTH_SHORT_HISTORY: '성장률 계산 이력 부족',
    KEY_DATE_NOT_STATED: '기준 날짜 미기재',
    KSD_EVENTS_NOT_READ: '예탁원 일정 미수집',
    LEVEL_FACT_NOT_PUBLISHED: '레벨 사실 미게시',
    LLM_PAUSED: '개발 중 로컬 모델 정지',
    MULTIPLE_NOT_COMPUTABLE: '배수 계산 불가',
    NEAREST_MISS: '가장 가까운 셋업이 서지 않음',
    NEWS_EMPTY: '뉴스 없음',
    NO_BASE: '베이스 없음',
    NO_DIVIDEND_RECORDED: '배당 기록 없음',
    NO_NEAREST_MISS: '가까운 셋업 없음',
    NO_SCENARIO: '시나리오 없음',
    NO_SETUP: '셋업 없음',
    NO_SETUP_MATCH: '맞는 셋업 없음',
    NO_STRUCTURE: '구조 없음',
    NO_SUPPORT_BAND: '지지 띠 없음',
    NO_V2_PACKAGE_FOR_PAIR: '셋업 쌍의 패키지 없음',
    NOT_COMPUTABLE: '계산 불가',
    NOT_STANDING: '셋업이 서지 않음',
    PAYOUT_NOT_COMPUTABLE: '배당성향 계산 불가',
    PEER_FIELD_MISSING: '피어 값 없음',
    PEER_FINANCIALS_MISSING: '피어 재무 없음',
    PEER_REFERENCE_UNREADABLE: '피어 기준 정보를 읽지 못함',
    PEER_SECTOR_UNKNOWN: '업종 분류 없음',
    PEER_UNIVERSE_MISSING: '피어 스냅샷 없음',
    PERIOD_BASIS_NOT_3M: '분기 손익이 3개월 기준이 아님',
    PERIODS_MISSING: '재무 기간 없음',
    PROFILE_FIELD_MISSING: '개요 항목 없음',
    QUOTE_MISSING: '종가 없음',
    RIM_BOOK_NOT_POSITIVE: '자본총계가 0 이하',
    RIM_INPUT_MISSING: 'S-RIM 입력 부족',
    RIM_NO_SHARES: '주식 수 없음',
    RIM_PERSISTENCE_OUT_OF_RANGE: '지속계수가 범위 밖',
    RISK_FREE_MISSING: '무위험금리 없음',
    SECTOR_BASIS_NOT_APPROVED: '섹터 기준 미승인',
    SECTOR_BASIS_NOT_DECLARED: '섹터 기준 미선언',
    SECTOR_BASIS_UNNAMED: '섹터 기준 이름 없음',
    SECTOR_BASIS_UNREADABLE: '섹터 기준을 읽지 못함',
    SECTOR_UNMAPPED: '섹터 미지정',
    SHARES_HISTORY_MISSING: '상장주식수 이력 없음',
    SHARES_HISTORY_QUARANTINED: '상장주식수 이력 격리됨',
    SHARES_HISTORY_UNREADABLE: '상장주식수 이력을 읽지 못함',
    SOURCES_CONFLICT: '출처 간 불일치',
    VALUATION_CONFIG_UNREADABLE: '밸류에이션 설정을 읽지 못함',
    VALUATION_NO_METHOD: '값을 낸 평가 방법 없음',
    WACC_MISSING: 'WACC 없음',
    WACC_NO_EQUITY_VALUE: '시가총액이 없어 WACC 계산 불가',
  },
};

/** 사전 한 칸 — 화면 글자, 생산자 원 코드, 사전에 있었나. */
export interface ReportTerm {
  text: string;
  code: string;
  known: boolean;
}

/** 코드 한 개 → 화면 말(없으면 원문 그대로 `known: false`). */
export function reportSay(kind: ReportVocab, code: string): ReportTerm {
  const dict = DICT[kind];
  return Object.hasOwn(dict, code) ? { text: dict[code], code, known: true } : { text: code, code, known: false };
}

/** 문장 조립용 — 화면 글자만. */
export function reportText(kind: ReportVocab, code: string): string {
  return reportSay(kind, code).text;
}

/** 툴팁 — 번역된 글자에는 원 코드, 번역이 없으면 "용어집에 아직 없는 코드"(glossary.ts `codeTip` 과 같은 문형). */
export function reportTip(t: ReportTerm, detail: string | null = null): string {
  const head = t.known ? `원 코드 ${t.code}` : `용어집에 아직 없는 코드 — 생산자 원문 ${t.code}`;
  return detail && detail !== t.code ? `${detail} · ${head}` : head;
}

const CODE_HEAD = /^([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+) — (.*)$/s;
/** 원인 코드 모양(대문자·숫자·밑줄). */
const CODE_WORD = /^[A-Z][A-Z0-9_]*$/;

/**
 * 서버 사유 문장 `CODE — 설명`(worker.blank_reason · data.blank_reason)을 코드와 설명으로 — 코드가 없으면 문장 전체가 설명이다.
 */
export function reasonParts(text: string): { code: string | null; detail: string } {
  const m = CODE_HEAD.exec(text);
  return m ? { code: m[1], detail: m[2] } : { code: null, detail: text };
}

/** 원인 한 개의 화면 모양 — 글자 · 툴팁 · 사전에 있었나. */
export interface CauseView {
  text: string;
  tip: string;
  known: boolean;
}

/**
 * 원인 두 모양을 같은 말로: `{code, detail}`(엔진·요청 실패·표·칸·입력) 또는 `CODE — 설명` 문장(사유 칸). 코드를 알면 짧은 한국어 +
 * 툴팁에 생산자 설명, 모르면 원 코드 그대로(숨기지 않음). 코드 없는 문장은 서버 문장 그대로다(이미 사람 말).
 */
export function causeView(cause: { code: string; detail: string | null } | string): CauseView {
  const { code, detail } = typeof cause === 'string' ? reasonParts(cause) : cause;
  // 코드 칸에 문장이 온 경우(워커가 엔진 원인을 `CODE: 설명` 없이 설명만 적으면 서버가 code = detail 로 싣는다)는 문장 그대로.
  if (code === null || !CODE_WORD.test(code)) {
    const text = detail ?? code ?? '';
    return { text, tip: text, known: true };
  }
  const t = reportSay('cause', code);
  return { text: t.text, tip: reportTip(t, detail), known: t.known };
}

/** 글 칸의 한 조각 — 생산자 글(`code: null`), 옮긴 코드, 또는 사전에 없는 코드 원문(`known: false`). */
export interface TextPart {
  text: string;
  code: string | null;
  known: boolean;
  /** 옮긴 코드 뒤에 생산자가 괄호로 단 설명(툴팁에). */
  note: string | null;
}

/** 조각 전체가 소문자 밑줄 식별자(`major_contract`) — 공시 커널 범주 같은 값. */
const LOWER_SNAKE = /^[a-z][a-z0-9]*(?:_[a-z0-9]+)+$/;
/** 글 안의 대문자 코드(`LLM_PAUSED`, `PULLBACK_RECLAIM`, 밑줄 없는 `D1`·`T2` 는 조각 전체일 때만) + 생산자 괄호 설명. */
const UPPER_CODE = /\b([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)\b(?: \(([^)]*)\))?/g;
const WHOLE_CODE = /^[A-Z][A-Z0-9_]*[A-Z0-9]$/;

/** 셋업 칸(`chart.*.setup`)에 오는 러너 셋업·타이밍·플레이북 코드 — 데스크 공용 사전(glossary.ts)에 이미 있다. */
const SETUP_DOMAINS: readonly Domain[] = ['setup', 'setupTiming', 'setupArchetype', 'setupPlaybook', 'playbook'];

function lookup(code: string, kind: 'category' | 'value'): string | null {
  if (kind === 'category' && Object.hasOwn(DICT.category, code)) return DICT.category[code];
  if (Object.hasOwn(DICT.value, code)) return DICT.value[code];
  if (Object.hasOwn(DICT.cause, code)) return DICT.cause[code];
  for (const d of SETUP_DOMAINS) {
    const t = term(d, code);
    if (t?.known) return t.text;
  }
  return null;
}

/**
 * 글 칸 표시값(근거 `display`)의 코드만 옮긴다 — 값은 바꾸지 않는다. ` · ` 로 나눈 조각이 통째로 코드면(`major_contract` ·
 * `D1` · `PULLBACK_RECLAIM`) 사전 말로, 글 안의 대문자 밑줄 코드(`요지 대기 — LLM_PAUSED (…)`)도 사전 말로(괄호 설명은 툴팁).
 * 사전에 없는 코드는 원문 그대로 `known: false`, 생산자 괄호 설명이 있으면 그 설명을 보인다. 코드가 아닌 글은 손대지 않는다.
 */
export function textParts(display: string, kind: 'category' | 'value' = 'value'): TextPart[] {
  const out: TextPart[] = [];
  display.split(' · ').forEach((part, i) => {
    if (i > 0) out.push({ text: ' · ', code: null, known: true, note: null });
    const word = part.trim();
    if (LOWER_SNAKE.test(word) || WHOLE_CODE.test(word)) {
      const text = lookup(word, kind);
      if (text !== null) return void out.push({ text, code: word, known: true, note: null });
      // 밑줄 있는 식별자만 "모르는 코드"다 — 밑줄 없는 대문자 낱말(KOSPI · NASDAQ · PER)은 생산자 글이다.
      if (word.includes('_')) return void out.push({ text: word, code: word, known: false, note: null });
    }
    let at = 0;
    for (const m of part.matchAll(UPPER_CODE)) {
      const start = m.index ?? 0;
      if (start > at) out.push({ text: part.slice(at, start), code: null, known: true, note: null });
      const code = m[1];
      const note = m[2] ?? null;
      const text = lookup(code, kind);
      if (text !== null) out.push({ text, code, known: true, note });
      else if (note) out.push({ text: note, code, known: true, note: null });
      else out.push({ text: code, code, known: false, note: null });
      at = start + m[0].length;
    }
    if (at < part.length) out.push({ text: part.slice(at), code: null, known: true, note: null });
  });
  return out;
}

/**
 * 공시 절 머리 한 줄(설계 §G11 `{total, digested, pending, cause}`) — "공시 12건 · 요지 9건 · 대기 3건 — 공시 요지 작업 정지(10.05 09:00부터)".
 * 원인의 사유·마지막 산출 시각·세부는 툴팁. 수는 서버 값 그대로(화면이 세지 않는다).
 */
export function digestLine(state: {
  total: number;
  digested: number;
  pending: number;
  cause: { code: string; detail: string | null; since: string | null; why: string | null; last_run_at: string | null } | null;
}): { text: string; tip: string | null; known: boolean } {
  const head = `공시 ${state.total}건 · 요지 ${state.digested}건${state.pending > 0 ? ` · 대기 ${state.pending}건` : ''}`;
  const c = state.cause;
  if (c === null) return { text: head, tip: null, known: true };
  const t = reportSay('cause', c.code);
  const since = c.since !== null ? `(${kstHm(c.since, 0)}부터)` : '';
  const tip = [c.why, c.detail, c.last_run_at !== null ? `마지막 산출 ${kstHm(c.last_run_at, 0)}` : null, t.known ? `원 코드 ${c.code}` : reportTip(t)]
    .filter((x): x is string => x !== null && x !== '')
    .join(' · ');
  return { text: `${head} — ${t.text}${since}`, tip, known: t.known };
}
