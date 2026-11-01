/**
 * DESK-1018 C5 `ui.macro_panel.v1` 손 견본 — Rust 골든(`macro_panel_now_a.json`, G4 에서 생산 예정) 전까지 개발 빌드 `?fixtures=` 와
 * vitest 용. 모양은 `surface_http/macro_panel.rs` 의 출력과 같다(칸 · 사유 · 빠진 항목). 값은 견본이지 시세가 아니다.
 * 담은 경우: 일별 값 · 주간 발표(H.10 — 낡지 않음) · 낡은 값(VIX, 36시간 규칙) · 값 없는 칸(K200 풋·콜 — 수집 전) · 2–10 차 ·
 * 스윕 오늘 등락(LIVE) · 스윕 대상 아님(QQQ) · KRIDX lane · 빠진 항목(약관 · 무료 원천 없음 · 미수집 lane) · K200 옵션 구획
 * (`surface_http/options_chain.rs` 모양 — 두 월물, 등가격 풋 IV 0 = 값 없음, 상장되지 않은 옆, 둘째 월물 체인은 기초자산 없이 가운데 없음).
 */
const pts = (start: number, step: number, n = 20, from = 1): [string, number][] =>
  Array.from({ length: n }, (_, i) => [`2026-09-${String(from + i).padStart(2, '0')}`, Math.round((start + step * i) * 1000) / 1000]);

const feature = (id: string, market: 'KR' | 'US', source: string, cadence: string, unit: string, value: number | null, previous: number | null, extra: Record<string, unknown> = {}) => ({
  id,
  kind: 'FEATURE',
  market,
  source,
  cadence,
  unit,
  value,
  date: value === null ? null : '2026-10-16',
  ts: value === null ? null : '2026-10-16T00:00:00.000000Z',
  available_at: value === null ? null : '2026-10-16T22:20:00.000000Z',
  quality: value === null ? null : 'HEALTHY',
  previous,
  previous_date: previous === null ? null : '2026-10-15',
  change: value !== null && previous !== null ? Math.round((value - previous) * 1e6) / 1e6 : null,
  change_pct: value !== null && previous !== null && unit !== 'PCT' && unit !== 'RATIO' ? Math.round((value / previous - 1) * 10000) / 100 : null,
  points: value === null ? [] : pts(previous ?? value, 0, 19).concat([['2026-10-16', value]]),
  stale: value === null ? null : false,
  stale_rule: value === null ? null : market === 'KR' ? 'kr_daily' : cadence === 'WEEKLY_RELEASE' ? 'us_weekly' : 'age',
  stale_after_minutes: value === null || market === 'KR' ? null : cadence === 'WEEKLY_RELEASE' ? 17280 : 2160,
  ...(unit === 'PCT' || unit === 'RATIO' ? { change_pct_blank_reason: '금리·비율 칸은 변화율을 내지 않음 — 변화(%p·차)만' } : {}),
  ...(market === 'KR' && value !== null ? { stale_after_minutes_blank_reason: '국장 일 종가 규칙 — 분 한도 대신 오늘 전 마지막 세션의 종가인지로 판정' } : {}),
  ...extra,
});

const missing = (id: string, market: 'KR' | 'US', source: string, unit: string) => {
  const why = `lake 에 ${id} 행이 아직 없음 — 그 수집 job 이 이 값을 쓰지 않음(수집 단계는 정의, 예약 작업 등록 여부는 이 화면에서 못 봄)`;
  const cell = feature(id, market, source, 'DAILY', unit, null, null) as Record<string, unknown>;
  for (const k of ['value', 'date', 'ts', 'available_at', 'quality', 'previous', 'previous_date', 'change', 'change_pct', 'stale', 'stale_rule', 'stale_after_minutes']) cell[`${k}_blank_reason`] = why;
  return cell;
};

const lane = (id: string, name: string, market: 'KR' | 'US', source: string, close: number, prev: number, today: Record<string, unknown>) => ({
  id,
  kind: 'D1_LANE',
  name,
  market,
  source,
  cadence: 'DAILY',
  unit: id.startsWith('KRIDX') ? 'INDEX' : 'PRICE',
  value: close,
  date: '2026-10-16',
  previous: prev,
  previous_date: '2026-10-15',
  change: Math.round((close - prev) * 1e6) / 1e6,
  change_pct: Math.round((close / prev - 1) * 10000) / 100,
  points: pts(prev - 1, 0.05, 19, 10).concat([['2026-10-16', close]]),
  stale: false,
  stale_rule: 'behind_benchmark_lane',
  benchmark: { id: market === 'KR' ? 'KOSPI' : 'SPY', date: '2026-10-16' },
  today,
});

const side = (close: number | null, volume: number | null, oi: number | null, iv: number | null, listed = true) =>
  listed
    ? {
        listed: true,
        close,
        volume,
        open_interest: oi,
        iv,
        ...(close === null ? { close_blank_reason: 'KRX 가 빈 칸으로 줌(그날 체결 없음 등)' } : {}),
        ...(iv === null ? { iv_blank_reason: 'KRX 가 0 으로 줌 — 옵션 가격·변동성의 0 은 값이 아님' } : {}),
      }
    : {
        listed: false,
        close: null,
        close_blank_reason: '그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)',
        volume: null,
        volume_blank_reason: '그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)',
        open_interest: null,
        open_interest_blank_reason: '그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)',
        iv: null,
        iv_blank_reason: '그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)',
      };
const ratioOf = (put: number, call: number) => ({ value: Math.round((put / call) * 10000) / 10000, put, call, rows_without_value: 0, thin_sample: call < 100 });

/** K200 옵션 구획 견본(2026-10-16 세션, 기초자산 746.4). */
export const K200_OPTIONS = {
  source: 'KRX_OPENAPI',
  attribution: '한국거래소 통계정보',
  session: '2026-10-16',
  available_at: '2026-10-16T23:20:00.000000Z',
  underlying: 746.4,
  scope: 'MONTHLY_REGULAR',
  put_call_volume: ratioOf(350, 170),
  put_call_oi: ratioOf(2100, 7000),
  expiries: [
    {
      expiry: '202611',
      series: 5,
      atm_strike: 747.5,
      call_iv: 19.8,
      put_iv: null,
      put_iv_blank_reason: 'KRX 가 0 으로 줌 — 옵션 가격·변동성의 0 은 값이 아님',
      max_oi_call: { strike: 747.5, open_interest: 3000 },
      max_oi_put: { strike: 745, open_interest: 1200 },
      put_call_volume: ratioOf(310, 150),
      put_call_oi: ratioOf(1600, 6900),
      // 최종거래일 = 둘째 목요일(휴장이면 앞 개장일) · 오늘 다음 개장일부터 그날까지(서버 계산, 배포 KR 거래일 달력).
      expiry_date: '2026-11-12',
      sessions_to_expiry: 9,
    },
    {
      expiry: '202612',
      series: 2,
      atm_strike: 745,
      call_iv: 21,
      put_iv: 23,
      max_oi_call: { strike: 745, open_interest: 60 },
      max_oi_put: { strike: 745, open_interest: 500 },
      put_call_volume: ratioOf(40, 20),
      // 콜 미결제 합 90 < 100 — 서버 표본 적음 표지(FIX-1021 B7, 비율 값은 그대로) 견본.
      put_call_oi: ratioOf(500, 90),
      // 달력 범위 밖 — 요일 규칙만으로 날짜를 짓지 않는다.
      expiry_date: null,
      expiry_date_blank_reason: '2026년 12월물 최종거래일(둘째 목요일 또는 그 앞 개장일)의 개장 여부가 배포 설정의 KR 거래일 달력에 없음',
      sessions_to_expiry: null,
      sessions_to_expiry_blank_reason: '2026년 12월물 최종거래일(둘째 목요일 또는 그 앞 개장일)의 개장 여부가 배포 설정의 KR 거래일 달력에 없음',
    },
  ],
  chains: [
    {
      expiry: '202611',
      atm_strike: 747.5,
      rows: [
        { strike: 745, atm: false, call: side(2.35, 100, 900, 20.5), put: side(1.2, 300, 1200, 22) },
        { strike: 747.5, atm: true, call: side(1.4, 50, 3000, 19.8), put: side(1.85, 10, 400, null) },
        { strike: 750, atm: false, call: side(0.62, 0, 3000, 19.1), put: side(null, null, null, null, false) },
      ],
    },
    {
      expiry: '202612',
      atm_strike: null,
      atm_strike_blank_reason: '기초자산 종가가 없어 등가격을 정할 수 없음 — KRX 지수 응답에 코스피 200 행이 없었음',
      rows: [],
      rows_blank_reason: '등가격 행사가가 없어 표의 가운데를 정할 수 없음 — 행사가를 지어내지 않음',
    },
  ],
  // 근월물 전 행사가 미결제(FIX-1021 B7 front_oi) — 체인 표(등가격 ±)보다 넓다. 상장되지 않은 옆은 null + 사유.
  front_oi: {
    expiry: '202611',
    rows: [
      { strike: 742.5, call_oi: 200, put_oi: 2600 },
      { strike: 745, call_oi: 900, put_oi: 1200 },
      { strike: 747.5, call_oi: 3000, put_oi: 400 },
      { strike: 750, call_oi: 3000, put_oi: null, put_oi_blank_reason: '그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)' },
      { strike: 752.5, call_oi: 1500, put_oi: 50 },
    ],
  },
  // 옵션 해석(options_chain.rs reading — 고정 규칙, 문장에 근거 숫자). 문장을 낼 수 없는 줄은 text null + 사유.
  reading: {
    rule: 'k200-options-reading.2026-10-25.1',
    authority: 'EXPLANATION_ONLY',
    front_month: '202611',
    lines: [
      { topic: 'PUT_CALL_OI', scope: 'FRONT_MONTH', text: '근월물(2026년 11월물) 미결제 풋/콜 0.23 — 콜 6,900 · 풋 1,600계약, 콜이 풋의 4.31배 — 콜 우위', numbers: { put_call_oi: 0.2319, call_oi: 6900, put_oi: 1600, lean: 'CALL', thin_sample: false } },
      { topic: 'PUT_CALL_OI', scope: 'ALL_MONTHS', text: '전체 월물 미결제 풋/콜 0.30 — 콜 7,000 · 풋 2,100계약, 콜이 풋의 3.33배 — 콜 우위', numbers: { put_call_oi: 0.3, call_oi: 7000, put_oi: 2100, lean: 'CALL', thin_sample: false } },
      { topic: 'MAX_PAIN', scope: 'FRONT_MONTH', text: '2026년 11월물 맥스페인 745 — 만기 정산가가 여기면 옵션 매수 쪽 내재가치 합이 가장 작음 · 종가 746.40 대비 −0.2%', numbers: { max_pain: 745, close: 746.4, gap_pct: -0.2, open_interest: 8500 } },
      { topic: 'IV_SKEW', scope: 'FRONT_MONTH', text: null, text_blank_reason: '2026년 11월물 콜 750 행 IV 없음 — 그날 체결 없는 행(종가 없음 또는 거래량 0) — KRX 가 적은 IV 는 자리값이라 변동성으로 쓰지 않음', numbers: null, numbers_blank_reason: '2026년 11월물 콜 750 행 IV 없음' },
    ],
  },
  degraded_rows: 0,
  stale: false,
  stale_rule: 'kr_daily',
};

const LIVE = { change_pct: 1.24, received_at: '2026-10-19T01:31:05.000000Z', status: 'LIVE', swept_as: 'XLK' };
const NOT_SWEPT = { change_pct: null, change_pct_blank_reason: '지도 장중 스윕 대상이 아님 — 일봉만(스윕은 지도 종목·업종지수·섹터 SPDR·기준 지수만 묻는다)' };

export const MACRO_PANEL = {
  data: {
    sections: [
      {
        id: 'RATES',
        cells: [
          feature('kr_rate_ktb_3y', 'KR', 'BOK_ECOS', 'DAILY', 'PCT', 2.912, 2.934),
          feature('kr_rate_ktb_10y', 'KR', 'BOK_ECOS', 'DAILY', 'PCT', 3.105, 3.12),
          feature('kr_rate_corp_aa_3y', 'KR', 'BOK_ECOS', 'DAILY', 'PCT', 3.401, 3.41),
          feature('kr_rate_corp_bbb_3y', 'KR', 'BOK_ECOS', 'DAILY', 'PCT', 9.88, 9.87),
          feature('us_rate_ust_2y', 'US', 'US_TREASURY', 'DAILY', 'PCT', 3.82, 3.86),
          feature('us_rate_ust_10y', 'US', 'US_TREASURY', 'DAILY', 'PCT', 4.16, 4.18),
          { ...feature('us_rate_ust_2s10s', 'US', 'US_TREASURY', 'DAILY', 'PCT_POINT', 0.34, 0.32), kind: 'SPREAD', inputs: ['us_rate_ust_10y', 'us_rate_ust_2y'], quality: null, quality_blank_reason: '두 값에서 계산한 차 — 수집기 품질 칸 없음(두 입력 칸의 품질을 봄)', change_pct: null, change_pct_blank_reason: '금리 차 칸은 변화율을 내지 않음 — 변화(%p)만' },
        ],
      },
      {
        id: 'FX',
        cells: [
          feature('kr_fx_fx_krw_ovrs_nmix_prpr', 'KR', 'KIS_OVERSEAS_DAILY', 'DAILY', 'KRW_PER_USD', 1384.5, 1379.2, { stale_rule: 'age', stale_after_minutes: 2160, stale_after_minutes_blank_reason: null }),
          feature('us_macro_usd_broad', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'INDEX', 121.83, 121.4, { date: '2026-10-09' }),
          feature('us_macro_usd_afe', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'INDEX', 112.1, 112.0),
          feature('us_macro_usd_eme', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'INDEX', 131.5, 131.2),
          feature('us_macro_fx_eur', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'USD_PER_EUR', 1.1612, 1.1655),
          feature('us_macro_fx_jpy', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'JPY_PER_USD', 151.2, 150.4),
          feature('us_macro_fx_cny', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'CNY_PER_USD', 7.12, 7.13),
          feature('us_macro_fx_krw', 'US', 'FED_H10', 'WEEKLY_RELEASE', 'KRW_PER_USD', 1381.0, 1376.9),
        ],
      },
      {
        id: 'VOLATILITY',
        cells: [
          feature('us_idx_vix_ovrs_nmix_prpr', 'US', 'KIS_OVERSEAS_DAILY', 'DAILY', 'INDEX', 18.42, 16.9, { stale: true }),
          feature('kr_mkt_vkospi', 'KR', 'KIS_INDEX_DAILY', 'DAILY', 'INDEX', 24.31, 23.8),
          missing('kr_opt_k200_put_call', 'KR', 'KRX_OPENAPI', 'RATIO'),
        ],
      },
      {
        id: 'COMMODITIES',
        cells: [feature('us_macro_wti', 'US', 'EIA', 'WEEKLY_RELEASE', 'USD_PER_BBL', 71.24, 72.05), feature('us_macro_brent', 'US', 'EIA', 'WEEKLY_RELEASE', 'USD_PER_BBL', 75.1, 75.8)],
      },
      {
        id: 'SECTOR_ETF',
        cells: [
          lane('QQQ', 'Invesco QQQ Trust', 'US', 'KIS_OVERSEAS_D1', 512.3, 508.1, NOT_SWEPT),
          lane('XLK', 'Technology Select Sector SPDR', 'US', 'KIS_OVERSEAS_D1', 241.2, 239.0, LIVE),
          lane('XLE', 'Energy Select Sector SPDR', 'US', 'KIS_OVERSEAS_D1', 88.4, 89.9, { ...LIVE, change_pct: -0.62, swept_as: 'XLE' }),
        ],
      },
      {
        id: 'KR_SECTOR',
        cells: [
          lane('KRIDX0013', 'KOSPI 전기·전자', 'KR', 'KIS_INDEX_DAILY', 31250.4, 30880.2, { ...LIVE, change_pct: 2.11, swept_as: '0013', status: 'CLOSED', status_reason: '정규장 밖(AFTER_HOURS) — 값은 마지막 정규장 스윕의 것' }),
          lane('KRIDX0005', 'KOSPI 음식료·담배', 'KR', 'KIS_INDEX_DAILY', 4120.8, 4133.1, { ...LIVE, change_pct: -0.3, swept_as: '0005', status: 'CLOSED', status_reason: '정규장 밖(AFTER_HOURS) — 값은 마지막 정규장 스윕의 것' }),
        ],
      },
    ],
    curve: {
      source: 'US_TREASURY',
      cadence: 'DAILY',
      unit: 'PCT',
      tenors: [
        [1, 'us_rate_ust_1m', 4.21],
        [3, 'us_rate_ust_3m', 4.12],
        [6, 'us_rate_ust_6m', 3.98],
        [12, 'us_rate_ust_1y', 3.85],
        [24, 'us_rate_ust_2y', 3.82],
        [60, 'us_rate_ust_5y', 3.9],
        [120, 'us_rate_ust_10y', 4.16],
        [360, 'us_rate_ust_30y', 4.71],
      ].map(([months, id, value]) => ({ id, months, value, date: '2026-10-16', previous: (value as number) + 0.02, change: -0.02, stale: false })),
    },
    k200_options: K200_OPTIONS,
    summary: ['us_rate_ust_10y', 'us_rate_ust_2s10s', 'us_macro_usd_broad', 'kr_fx_fx_krw_ovrs_nmix_prpr', 'us_idx_vix_ovrs_nmix_prpr', 'kr_mkt_vkospi', 'us_macro_wti'],
    omitted: [
      { code: 'DESK_MACRO_SOURCE_TERMS', items: ['VIX9D', 'VIX3M', 'VIX6M', 'VVIX', 'OVX', 'GVZ'], reason: 'Cboe 지수·풋콜 — 약관이 저장을 금지해 수집을 멈춤(VIX 는 KIS 해외지수로) — VIX 기간구조·VVIX·OVX·GVZ 는 KIS 해외지수 마스터에 없어 대체 원천 없음' },
      { code: 'DESK_MACRO_NO_FREE_SOURCE', items: ['COPPER', 'BTC'], reason: '허용된 무료 원천 없음 — 구리 = IMF 약관 확인 못 함, 비트코인 = Coinbase 가 재사용 금지' },
      { code: 'DESK_MACRO_LANE_NOT_COLLECTED', items: ['TIGER 200 IT', 'TIGER 200 금융'], reason: 'KR TIGER 200 섹터 ETF — lake 에 D1 일봉이 없음(KR 일봉 수집은 주식 보드만)' },
    ],
    rules: {
      change: '변화 = 최신 값 − 바로 앞 점(금리는 %p) · 변화율 = 그 변화 ÷ 앞 값(금리·비율 칸은 없음) · 미니 선 = 마지막 20점',
      krx_label: '한국거래소 통계정보(K200 옵션 풋·콜 비율 — KRX Open API 이용약관 제10조③ 출처 표기)',
    },
  },
  files: [
    { name: 'lake_features_kr', path: 'data/lake/features/features/market=KR/scope=MARKET', status: 'OK', blank_reason: null },
    { name: 'lake_features_us', path: 'data/lake/features/features/market=US/scope=MARKET', status: 'OK', blank_reason: null },
  ],
};

/** 견본이 평가된 시각(장 마감 뒤 KST 저녁). */
export const MACRO_PANEL_NOW = '2026-10-19T09:00:00Z';
