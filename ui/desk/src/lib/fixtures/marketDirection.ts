/**
 * `ui.market_direction.v1` 손 견본 — Rust 골든 전까지 개발 빌드 `?fixtures=` 와 vitest 용. 모양은 `surface_http/market_direction.rs`
 * 의 출력과 같다(근거 · 사유 · 판정 · 옵션 한 줄). 값은 견본이지 시세가 아니다.
 * 담은 경우: 국장 근거 넷(백분위 셋 + 추세) → 중립(우호 1 · 경계 1), 미장 = 추세 · VIX 관례 구간(백분위 없음 + 사유) · 달러 백분위 ·
 * 10년물 폭 → 우호, 판정 없음 사유는 테스트가 근거를 지워 만든다, 옵션 한 줄(체인 월물 풋/콜 미결제 — 이번 달 9거래일 중 순위).
 */
const reason = (code: string, text: string) => ({ code, text });

const ev = (o: Record<string, unknown>) => ({
  value: null,
  percentile: null,
  window_points: null,
  lean: null,
  lean_word: null,
  band: null,
  meaning: null,
  as_of: '2026-10-26',
  stale: false,
  ...o,
});

export const MARKET_DIRECTION = {
  data: {
    rule: 'direction.2026-10-27.1',
    markets: [
      {
        market: 'KR',
        evidence: [
          ev({ key: 'KR_VKOSPI', label: '변동성 · VKOSPI', value: 21.8, unit: 'INDEX', percentile: 62, window_points: 252, lean: 'NEUTRAL', lean_word: '중립', band: '보통', meaning: '1년 중 62% — 보통 수준', how: '높을수록 큰 흔들림을 예상 · 30% 아래 우호, 70% 위 경계', source: '한국거래소 VKOSPI 종가(KIS 업종 0503)' }),
          ev({ key: 'KR_PUT_CALL_5D', label: '풋/콜 거래량 · 5일', value: 1.06, unit: 'RATIO', percentile: 81, window_points: 252, lean: 'CAUTION', lean_word: '경계', band: '많음', meaning: '1년 중 81% — 하락 대비가 평소보다 많음', how: '풋 거래량 ÷ 콜 거래량의 5일 평균 · 높을수록 하락 대비 수요 · 70% 위 경계, 30% 아래 우호', source: '한국거래소 통계정보(K200 옵션 거래량)' }),
          ev({ key: 'KR_TREND', label: '코스피 추세', value: 2604.11, unit: 'WORD', percentile_blank_reason: reason('NOT_APPLICABLE', '추세는 백분위가 아니라 평균선 규칙으로 읽음'), window_points_blank_reason: reason('NOT_APPLICABLE', '추세는 백분위가 아니라 평균선 규칙으로 읽음'), lean: 'FAVORABLE', lean_word: '우호', band: '상승', meaning: '20일 · 60일 평균 위 — 상승 유지', how: '종가가 20일 평균 위 · 20일 평균이 60일 평균 위 · 20일 평균이 5일 전보다 높음 = 상승 우호, 모두 반대 = 하락 경계, 그 밖 횡보 중립', source: '코스피 완료 일봉' }),
          ev({ key: 'KR_BREADTH_5D', label: '오른 종목 비율 · 5일', value: 44, unit: 'PCT', percentile: 35, window_points: 252, lean: 'NEUTRAL', lean_word: '중립', band: '평소', meaning: '1년 중 35% — 평소 수준', how: '5일 동안 오른 종목 ÷ (오른 + 내린 종목) · 높을수록 많은 종목이 함께 오름 · 70% 위 우호, 30% 아래 경계', source: '한국거래소 코스피 등락 종목 수(종가)' }),
        ],
        counts: { FAVORABLE: 1, NEUTRAL: 2, CAUTION: 1 },
        verdict: 'NEUTRAL',
        verdict_word: '중립',
        score: 0,
        sentence: '코스피 상승 추세 · 그러나 하락 대비(풋) 늘어남',
      },
      {
        market: 'US',
        evidence: [
          ev({ key: 'US_TREND', label: 'S&P 500 추세', value: 683.1, unit: 'WORD', percentile_blank_reason: reason('NOT_APPLICABLE', '추세는 백분위가 아니라 평균선 규칙으로 읽음'), window_points_blank_reason: reason('NOT_APPLICABLE', '추세는 백분위가 아니라 평균선 규칙으로 읽음'), lean: 'FAVORABLE', lean_word: '우호', band: '상승', meaning: '20일 · 60일 평균 위 — 상승 유지', how: '종가가 20일 평균 위 · 20일 평균이 60일 평균 위 · 20일 평균이 5일 전보다 높음 = 상승 우호, 모두 반대 = 하락 경계, 그 밖 횡보 중립', source: 'SPY 완료 일봉', as_of: '2026-10-24' }),
          ev({ key: 'US_VIX', label: '변동성 · VIX', value: 18.39, unit: 'INDEX', percentile_blank_reason: reason('NOT_READY', 'VIX 이력 15일 — 1년 백분위는 252일부터(과거 백필 = 정민님 승인 대기)'), window_points_blank_reason: reason('NOT_READY', 'VIX 이력 15일 — 1년 백분위는 252일부터(과거 백필 = 정민님 승인 대기)'), lean: 'NEUTRAL', lean_word: '중립', band: '보통', meaning: '관례 구간 보통 — 1년 비교는 이력 15일이라 아직 없음', how: '관례 구간 — 15 아래 낮음 우호, 15–20 보통 중립, 20 위 높음 경계(1년 이력이 쌓이면 백분위로 바뀜)', source: 'VIX 종가(KIS 해외지수)', as_of: '2026-10-24' }),
          ev({ key: 'US_DOLLAR_20D', label: '달러 · 20일', value: -1.42, unit: 'INDEX_CHANGE', percentile: 12.5, window_points: 240, lean: 'FAVORABLE', lean_word: '우호', band: '약세', meaning: '최근 240일 중 12.5% — 달러가 약해짐', how: '연준 H.10 광의 달러지수의 20점 변화 · 높을수록 달러 강세(위험자산 부담) · 80% 위 경계, 20% 아래 우호 · 주 1회 발표라 며칠 늦음', source: '연준 H.10 광의 달러지수', as_of: '2026-10-17' }),
          ev({ key: 'US_10Y_20D', label: '미 10년물 · 20일', value: 0.08, unit: 'PCT_POINT', percentile_blank_reason: reason('NOT_APPLICABLE', '금리 변화는 백분위가 아니라 고정 폭으로 읽음'), window_points_blank_reason: reason('NOT_APPLICABLE', '금리 변화는 백분위가 아니라 고정 폭으로 읽음'), lean: 'NEUTRAL', lean_word: '중립', band: '보합', meaning: '지금 4.16% · 20일 +0.08%p — 큰 움직임 없음', how: '10년 국채 금리의 20점 변화 · +0.25%p 이상 경계(금리 급등은 주식 부담), −0.25%p 이하 우호', source: '미 재무부 국채 금리(Treasury yields)', as_of: '2026-10-24' }),
        ],
        counts: { FAVORABLE: 2, NEUTRAL: 2, CAUTION: 0 },
        verdict: 'FAVORABLE',
        verdict_word: '우호',
        score: 2,
        sentence: 'S&P 500 상승 추세 · 달러 약세',
      },
    ],
    options_read: {
      vkospi_band: '보통',
      vkospi_percentile: 62,
      put_call_oi: 1.19,
      put_call_oi_rank: 2,
      put_call_oi_points: 9,
      lean: 'CAUTION',
      lean_word: '경계',
      sentence: '변동성 보통, 풋 미결제가 콜의 1.19배 — 최근 9거래일 중 2번째로 높음, 하락 대비가 최근보다 많음',
      as_of: '2026-10-26',
    },
    night: [
      { key: 'K200_NIGHT_FUTURE', name: 'K200 야간선물', change_pct: 2.63, price: 872.35, move_percentile: 94.1, move_points: 252, size: '큰 상승', lean: 'FAVORABLE', lean_word: '우호', read: '1년 하루 변동 중 상위 6% 크기 — 큰 상승', basis: '코스피 하루 변동과 비교(야간선물 자체 이력은 쌓지 않음)' },
      { key: '005930', name: '삼성전자', change_pct: 1.02, price: 71000, move_percentile: 52.4, move_points: 252, size: '평소 크기', lean: 'NEUTRAL', lean_word: '중립', read: '1년 하루 변동 중 상위 48% 크기 — 평소 크기', basis: '이 종목 정규장 하루 변동과 비교' },
      { key: '000660', name: 'SK하이닉스', change_pct: 2.4, price: null, price_blank_reason: { code: 'NOT_APPLICABLE', text: '야간 행에 가격 없음' }, move_percentile: null, move_percentile_blank_reason: { code: 'NOT_READY', text: '하루 변동 80/120 — 크기를 견주기에 모자람' }, move_points: 80, size: null, size_blank_reason: { code: 'NOT_READY', text: '하루 변동 80/120 — 크기를 견주기에 모자람' }, lean: null, lean_word: null, read: null, read_blank_reason: { code: 'NOT_READY', text: '하루 변동 80/120 — 크기를 견주기에 모자람', have: 80, need: 120, unit: '거래일' }, basis: '이 종목 정규장 하루 변동과 비교' },
    ],
    rules: {
      verdict: '근거마다 우호 +1 · 중립 0 · 경계 −1 → 합 +2 이상 우호, −2 이하 경계, 그 밖 중립 · 기울기를 읽은 근거가 3개 미만이면 판정 없음',
      percentile: '% = 최근 252거래일(모자라면 가진 점 전부, 120점 이상) 가운데 지금 값 이하인 점의 비율 · 30% 아래 · 70% 위를 낮음 · 높음으로 읽음(달러는 20 · 80)',
      note: '해석 도움말 — 고정 규칙이며 측정된 매매 우위가 아님 · 러너의 선정 · 진입 · 수량에 쓰지 않음',
    },
  },
  files: [
    { name: 'lake_features_kr', path: 'data/lake/features/features/market=KR/scope=MARKET', status: 'OK', blank_reason: null },
    { name: 'lake_features_us', path: 'data/lake/features/features/market=US/scope=MARKET', status: 'OK', blank_reason: null },
  ],
};

/** 견본이 평가된 시각(국장 장 시작 전 KST 아침). */
export const MARKET_DIRECTION_NOW = '2026-10-26T23:10:00Z';
