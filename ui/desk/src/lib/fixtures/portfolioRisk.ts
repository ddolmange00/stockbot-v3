/**
 * `ui.portfolio_risk.v1` 견본 — Rust 표면(`surface_http/runtime/portfolio_risk.rs`)의 답 모양 그대로(손으로 쓴 견본). Rust 골든이
 * 생기면 그 파일로 바꾼다 — 그 전까지 오늘 손익 식은 `portfolio_risk.rs` 단위 테스트(`pyramid_and_partial_sell_split_base_and_session_shares`)가 고정한다.
 * 국장 = 보유 3(전기전자 2 · IT 서비스 1) · 오늘 다 판 종목 1 · 평가 전 로트 1(빠짐), 숫자는 서버 규칙대로 맞춘 값:
 * 비중 = 평가액 ÷ 3,914,000 · 포트 베타 = (1.08×2,172,000 + 1.42×1,070,000 + 0.92×672,000) ÷ 3,914,000 · 오늘 = 27,000 + 19,500 − 10,000 + 13,000.
 * 강약 = 오늘 %(기준가 ÷ 기준 종가 − 1) − KOSPI +0.85 %(업종지수 0001 스윕) · − 업종지수 0013 +1.10 %, 서버가 반올림 전 값으로 뺀 뒤 둘째 자리:
 * 삼성전자 72,400 ÷ 71,500 → +1.2587 % · SK하이닉스 214,000 ÷ 209,500 → +2.1480 % · NAVER 168,000 ÷ 170,500 → −1.4663 %(업종지수 0026 스윕 낡음 → 섹터 대비 없음).
 * 미장 = 계좌 없음(사유는 서버 사유 객체 모양 — 입구에서 문장으로), 기준 종목 SPY 스윕 행 없음.
 */
const RULES = {
  sector: '섹터 = 지도 분류(국장 KIS 업종 대분류 · 미장 스크리너 섹터), 비중 = 평가액 ÷ 평가된 보유 합',
  beta: '베타 = stock_data::factor 시장 위험 커널(창 60, 최소 30) — 기준 종목과 겹치는 완성 일봉; 포트 베타 = 평가액 가중 평균, 베타 조정 노출 = Σ 평가액 × 베타 ÷ NAV',
  correlation: '상관 = 두 보유의 일간 종가 수익률 피어슨 r, 겹치는 최근 60세션, 40개 미만이면 없음, 평가액 큰 20개까지',
  day: '오늘 손익 = 기준 세션(오늘 전 마지막 완료 세션) 종가에 들고 있던 몫 × (기준가 − 그 종가) + 오늘 산 몫 × (기준가 − 체결가) + 오늘 판 몫 × (체결가 − 참조가: 기준 세션 몫이면 그 종가, 오늘 산 몫이면 체결가, 먼저 들어온 몫부터); 수수료 전 gross, 오늘 체결의 배분 수수료·세금은 따로; 체결 시각·가격·기준 종가·기준가 중 하나라도 없으면 값 없음, 합계는 모든 종목이 값을 낼 때만',
  strength:
    '오늘 % = 러너 기준가(mark) ÷ 기준 세션 완료 일봉 종가 − 1(오늘 손익과 같은 기준가·종가; 정규장 중 러너가 낡았다고 한 기준가와 세션 전 기준가는 없음); 지수 대비 = 오늘 % − 기준 종목의 오늘 %(지도 장중 스윕의 KIS 전일 대비율); 섹터 대비 = 오늘 % − 섹터의 오늘 %: 국장 = 종목의 KIS 업종(섹터 노출과 같은 분류)의 KIS 업종지수 대비율, 미장 = 종목 스크리너 섹터를 선언 매핑이 짝지은 SPDR 섹터 ETF 대비율(지도 장중 섹터와 같은 규칙); 스윕 값은 오늘 손익의 세션 것만, 정규장 중 5주기보다 오래되면 없음; 차이는 반올림 전 값으로; 기여 = 그 종목의 오늘 손익(수수료 전)',
};

const basis = (base_close: number | null) => ({ session: '2026-10-16', base_session: '2026-10-15', base_close });

const unjudgeable = (text: string, input: string) => ({ code: 'UNJUDGEABLE', text, input, quality: '값 없음' });
const stale = (text: string, as_of: string) => ({ code: 'STALE', text, as_of });
const notReady = (text: string) => ({ code: 'NOT_READY', text });

const ELEC = { kind: 'KIS_INDEX', code: '0013', name: '전기전자' };
const ELEC_AT = '2026-10-16T05:12:12.000000Z';
const NAVER_SECTOR_WHY = stale('업종지수 0026 IT 서비스 의 마지막 스윕 값이 412초 전 — 정규장 중 5주기(300초)를 넘음', '2026-10-16T05:05:20.000000Z');

const kr = {
  market: 'KR',
  account: { account_id: 'KR-PAPER-1', currency: 'KRW', scale: 0 },
  summary: {
    holdings: 4,
    market_value_total: 3914000,
    nav: 20000000,
    portfolio_beta: 1.145,
    beta_coverage_bp: 10000,
    beta_adjusted_exposure_bp_of_nav: 2242,
    day_gross: 49500,
    day_fees: 1563,
    day_net: 47937,
    day_sessions: { session: '2026-10-16', base_session: '2026-10-15' },
    mean_pairwise_corr: 0.47,
    largest_sector: { id: 'KR:0013', name: '전기전자', weight_bp: 8283 },
  },
  sectors: [
    { id: 'KR:0013', name: '전기전자', market_value: 3242000, weight_bp: 8283, holdings: 2 },
    { id: 'KR:0026', name: 'IT 서비스', market_value: 672000, weight_bp: 1717, holdings: 1 },
  ],
  holdings: [
    {
      instrument_id: 'KR_005930',
      symbol: '005930',
      name: '삼성전자',
      held: true,
      qty: 30,
      sector_id: 'KR:0013',
      sector_name: '전기전자',
      market_value: 2172000,
      weight_bp: 5549,
      beta: 1.08,
      beta_sample: 60,
      corr_index: 0.81,
      mark: { price: '72400', source: 'TRADE', as_of: '2026-10-16T05:12:00.000000Z', status: 'LIVE' },
      day: { gross: 27000, realized: 0, unrealized: 27000, fees: 0, net: 27000, prev_qty: 30, bought: 0, sold: 0, basis: basis(71500) },
      base_close: 71500,
      today_pct: 1.26,
      vs_index_pp: 0.41,
      sector_source: ELEC,
      sector_today_pct: 1.1,
      sector_at: ELEC_AT,
      vs_sector_pp: 0.16,
    },
    {
      instrument_id: 'KR_000660',
      symbol: '000660',
      name: 'SK하이닉스',
      held: true,
      qty: 5,
      sector_id: 'KR:0013',
      sector_name: '전기전자',
      market_value: 1070000,
      weight_bp: 2734,
      beta: 1.42,
      beta_sample: 60,
      corr_index: 0.77,
      mark: { price: '214000', source: 'TRADE', as_of: '2026-10-16T05:12:00.000000Z', status: 'LIVE' },
      // 기준 세션 3주 × (214,000 − 209,500) + 오늘 2주 @ 211,000 × 3,000.
      day: { gross: 19500, realized: 0, unrealized: 19500, fees: 63, net: 19437, prev_qty: 3, bought: 2, sold: 0, basis: basis(209500) },
      base_close: 209500,
      today_pct: 2.15,
      vs_index_pp: 1.3,
      sector_source: ELEC,
      sector_today_pct: 1.1,
      sector_at: ELEC_AT,
      vs_sector_pp: 1.05,
    },
    {
      instrument_id: 'KR_035420',
      symbol: '035420',
      name: 'NAVER',
      held: true,
      qty: 4,
      sector_id: 'KR:0026',
      sector_name: 'IT 서비스',
      market_value: 672000,
      weight_bp: 1717,
      beta: 0.92,
      beta_sample: 60,
      corr_index: 0.55,
      mark: { price: '168000', source: 'TRADE', as_of: '2026-10-16T05:12:00.000000Z', status: 'LIVE' },
      day: { gross: -10000, realized: 0, unrealized: -10000, fees: 0, net: -10000, prev_qty: 4, bought: 0, sold: 0, basis: basis(170500) },
      base_close: 170500,
      today_pct: -1.47,
      vs_index_pp: -2.32,
      sector_source: { kind: 'KIS_INDEX', code: '0026', name: 'IT 서비스' },
      sector_today_pct: null,
      sector_today_pct_blank_reason: NAVER_SECTOR_WHY,
      sector_at: null,
      sector_at_blank_reason: NAVER_SECTOR_WHY,
      vs_sector_pp: null,
      vs_sector_pp_blank_reason: { ...NAVER_SECTOR_WHY, text: `업종지수 0026 IT 서비스 오늘 % 없음 — ${NAVER_SECTOR_WHY.text}` },
    },
    {
      instrument_id: 'KR_000270',
      symbol: '000270',
      held: false,
      // 기준 세션 10주를 98,300 에 다 팖(기준 종가 97,000) — 실현 몫만, 수수료·세금 1,500.
      day: { gross: 13000, realized: 13000, unrealized: 0, fees: 1500, net: 11500, prev_qty: 10, bought: 0, sold: 10, basis: basis(97000) },
    },
  ],
  excluded: [{ instrument_id: 'KR_035720', symbol: '035720', day: null, reason: '로트 1개의 러너 평가값(valuation.market_value) 없음 — 표시 평가 전이거나 시세 없음' }],
  correlation: {
    codes: ['005930', '000660', '035420'],
    matrix: [
      [1, 0.74, 0.38],
      [0.74, 1, 0.29],
      [0.38, 0.29, 1],
    ],
    window: 60,
    min: 40,
    max_holdings: 20,
    pairs_insufficient: 0,
  },
  benchmark: { instrument_id: 'KOSPI', sessions: 250 },
  strength: {
    session: '2026-10-16',
    session_state: 'REGULAR',
    sweep_status: 'LIVE',
    sweep_status_reason: null,
    sweep_as_of: '2026-10-16T05:12:30.000000Z',
    benchmark_source: { kind: 'KIS_INDEX', code: '0001', name: 'KOSPI composite index' },
    benchmark_today_pct: 0.85,
    benchmark_at: '2026-10-16T05:12:10.000000Z',
  },
  row_defects: [],
  rules: RULES,
};

const SPY_WHY = notReady('스윕 저장소에 SPY 의 종목 행이 없음 — 수요에 든 뒤 첫 종목 주기 전이거나 KIS 가 답하지 않음');

const us = {
  market: 'US',
  account: null,
  account_blank_reason: { code: 'NOT_APPLICABLE', text: '포트폴리오 문서에 계좌 없음' },
  summary: {
    holdings: 0,
    market_value_total: 0,
    nav: null,
    nav_blank_reason: unjudgeable('계좌 표시 평가(valuation.nav_mark) 없음', '러너 표시 평가'),
    portfolio_beta: null,
    portfolio_beta_blank_reason: unjudgeable('베타를 낸 보유가 없음(일봉·기준 지수 겹침 부족)', '레이크 D1 · 기준 종목'),
    beta_coverage_bp: null,
    beta_coverage_bp_blank_reason: unjudgeable('베타를 낸 보유가 없음(일봉·기준 지수 겹침 부족)', '레이크 D1 · 기준 종목'),
    beta_adjusted_exposure_bp_of_nav: null,
    beta_adjusted_exposure_bp_of_nav_blank_reason: unjudgeable('계좌 표시 평가(valuation.nav_mark) 없음', '러너 표시 평가'),
    day_gross: null,
    day_gross_blank_reason: unjudgeable('보유도 오늘 체결도 없음', '실행 원장 체결 · 레이크 D1 · 거래소 달력'),
    day_fees: null,
    day_fees_blank_reason: unjudgeable('보유도 오늘 체결도 없음', '실행 원장 체결 · 레이크 D1 · 거래소 달력'),
    day_net: null,
    day_net_blank_reason: unjudgeable('보유도 오늘 체결도 없음', '실행 원장 체결 · 레이크 D1 · 거래소 달력'),
    day_sessions: { session: '2026-10-15', base_session: '2026-10-14' },
    mean_pairwise_corr: null,
    mean_pairwise_corr_blank_reason: unjudgeable('겹치는 일간 수익률이 40개 이상인 보유 쌍이 없음', '레이크 D1'),
    largest_sector: null,
    largest_sector_blank_reason: { code: 'NOT_APPLICABLE', text: '평가된 보유 없음' },
  },
  sectors: [],
  holdings: [],
  excluded: [],
  correlation: { codes: [], matrix: [], window: 60, min: 40, max_holdings: 20, pairs_insufficient: 0 },
  benchmark: { instrument_id: 'SPY', sessions: 250 },
  strength: {
    session: '2026-10-15',
    session_state: 'CLOSED',
    sweep_status: 'CLOSED',
    sweep_status_reason: '정규장 밖(CLOSED) — 값은 마지막 정규장 스윕의 것',
    sweep_as_of: '2026-10-15T19:59:00.000000Z',
    benchmark_source: { kind: 'ETF', symbol: 'SPY', name: 'SPDR S&P 500 ETF Trust', venue: 'AMS' },
    benchmark_today_pct: null,
    benchmark_today_pct_blank_reason: SPY_WHY,
    benchmark_at: null,
    benchmark_at_blank_reason: SPY_WHY,
  },
  row_defects: [],
  rules: RULES,
};

export const PORTFOLIO_RISK = {
  kr: { data: kr, files: [] },
  us: { data: us, files: [] },
};
