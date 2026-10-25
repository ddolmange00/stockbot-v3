/**
 * DESK-1018 C6 `ui.instrument_flow_intraday.v1` 손 견본 — Rust 골든(`instrument_flow_intraday_kr.json` · `_us.json`, G4 생산 예정) 전까지
 * 개발 빌드 `?fixtures=` 와 vitest 용. 모양은 `surface_http/analysis/flow_intraday.rs` 의 출력과 같다. 값은 견본이지 시세가 아니다.
 * 국장(005930) = 소켓 종목: 외국계 · 프로그램 · 추정 가집계 · 체결강도 · 대량체결 · 10단 변화. 미장(NVDA) = 소켓 종목이지만 1호가만,
 * 투자자 유형 = 시장 미지원, FINRA 공매도 = 원천 정지.
 */
const FINRA_STOPPED =
  '원천 정지 — 약관, Public 자격 계정 대기(FINRA 공매도 수집 작업 정지 2026-10-18 · 자격 없는 파일·API 수집은 약관상 불가)';

const minutes = (n: number, cttr: boolean): unknown[] =>
  Array.from({ length: n }, (_, i) => [
    `${String(9 + Math.floor((i + 30) / 60)).padStart(2, '0')}:${String((i + 30) % 60).padStart(2, '0')}`,
    cttr ? Math.round((95 + i * 1.7) * 100) / 100 : null,
    1200 + i * 40,
    1100 + i * 15,
    i % 3,
    35 + i,
  ]);

const ladder = (seed: number): (number | null)[] => Array.from({ length: 10 }, (_, k) => ((seed * 37 + k * 11) % 23) * 100 - 1100);

const kr = {
  data: {
    market: 'KR',
    symbol: '005930',
    session_state: 'REGULAR',
    in_session: true,
    summary: {
      foreign_member_net_qty: 123000,
      program_net_qty: -41000,
      program_net_amount_krw: -2507150000,
      cttr_last: '128.40',
      buy_ratio_session: '0.531200',
      large_buy: 7,
      large_sell: 3,
      large_net: 4,
    },
    investor: {
      status: 'LIVE',
      date: '2026-10-19',
      as_of: '2026-10-19T02:05:10.000000Z',
      foreign_member: [
        { slot: '093000', time: '09:30:00', at: '2026-10-19T00:30:00.000000Z', net_qty: 52000, net_qty_change: 52000, buy_qty: 180000, sell_qty: 128000, revision: 0 },
        { slot: '100000', time: '10:00:00', at: '2026-10-19T01:00:00.000000Z', net_qty: 98000, net_qty_change: 46000, buy_qty: 310000, sell_qty: 212000, revision: 0 },
        { slot: '110000', time: '11:00:00', at: '2026-10-19T02:00:00.000000Z', net_qty: 123000, net_qty_change: 25000, buy_qty: 402000, sell_qty: 279000, revision: 1 },
      ],
      program: [
        { slot: '093000', time: '09:30:00', at: '2026-10-19T00:30:00.000000Z', net_qty: -12000, net_qty_change: -12000, buy_qty: 40000, sell_qty: 52000, revision: 0, net_amount_raw: '-733200000', net_amount_change_raw: '-733200000', net_amount_krw: -733200000, net_amount_change_krw: -733200000, buy_amount_krw: 2444000000, sell_amount_krw: 3177200000 },
        { slot: '110000', time: '11:00:00', at: '2026-10-19T02:00:00.000000Z', net_qty: -41000, net_qty_change: -29000, buy_qty: 90000, sell_qty: 131000, revision: 0, net_amount_raw: '-2507150000', net_amount_change_raw: '-1773950000', net_amount_krw: -2507150000, net_amount_change_krw: -1773950000, buy_amount_krw: 5503500000, sell_amount_krw: 8010650000 },
      ],
      estimate: [
        { slot: '1', received_at: '2026-10-19T00:35:02.000000Z', foreign_net_qty: 30000, institution_net_qty: null, sum_net_qty: 30000, institution_net_qty_blank_reason: '추정 가집계 응답에 이 칸(institution_net_qty)이 없음' },
        { slot: '2', received_at: '2026-10-19T02:25:03.000000Z', foreign_net_qty: 61000, institution_net_qty: -8000, sum_net_qty: 53000 },
      ],
      amount_unit: 'KRW',
      amount_unit_basis: '프로그램 매매 금액 = 원 — KIS 예제에 단위가 없어 저장 행으로 잼: 2026-10-23 세션 investor_intraday.v1 PROGRAM 행 중 매수 1,000주 넘는 108,010행에서 매수 금액 ÷ 매수 주식 수 ÷ 그 행의 현재가 = 중앙값 0.999(1~99 백분위 0.966~1.032, 전부 0.8~1.25) · 백만원이면 이 비가 0.000001',
    },
    strength: {
      status: 'LIVE',
      date: '2026-10-19',
      as_of: '2026-10-19T02:31:59.000000Z',
      side_source: 'CCLD_DVSN',
      direction_unverified: false,
      columns: ['time', 'cttr', 'buy_volume', 'sell_volume', 'other_volume', 'trades'],
      minutes: minutes(30, true),
      cttr_last: '128.40',
      buy_ratio_session: '0.531200',
    },
    large_prints: {
      status: 'LIVE',
      date: '2026-10-19',
      rule: { floor: '100000000', currency: 'KRW', relative_multiple: '10', relative_min_prints: 200 },
      counts: { buy: 7, sell: 3, none: 0, net: 4 },
      rows: [
        { at: '2026-10-19T02:31:12.000000Z', time: '11:31', price: '61200', qty: 4200, amount: '257040000', side: 'BUY', side_source: 'CCLD_DVSN', rule: 'FLOOR' },
        { at: '2026-10-19T02:12:40.000000Z', time: '11:12', price: '61000', qty: 2000, amount: '122000000', side: 'SELL', side_source: 'CCLD_DVSN', rule: 'FLOOR' },
      ],
      cut: 8,
      streamed: true,
    },
    depth: {
      status: 'LIVE',
      date: '2026-10-19',
      as_of: '2026-10-19T02:31:59.000000Z',
      levels: 10,
      bid_total: 412300,
      ask_total: 388100,
      columns: ['time', 'bid_total', 'ask_total', 'bid_change', 'ask_change'],
      minutes: Array.from({ length: 30 }, (_, i) => [`10:${String(i + 2).padStart(2, '0')}`, 400000 + i * 410, 390000 - i * 60, i === 0 ? null : 410, i === 0 ? null : -60]),
      heatmap: Array.from({ length: 12 }, (_, i) => ({ time: `11:${String(20 + i).padStart(2, '0')}`, best_bid: '61100', best_ask: '61200', bid: ladder(i), ask: ladder(i + 5) })),
      heat_minutes: 60,
    },
    short_volume: { status: 'NOT_IN_PANEL', blank_reason: '국장 공매도는 이 장중 패널의 줄이 아님 — 미장 Reg SHO 일 공매도량 자리(국장 장중 공매도 원천 수집 없음)' },
    gaps: [],
    rules: {
      large_print: '대량체결 = 건별 금액(가격 × 수량) ≥ 100000000 KRW 이거나, 그 세션 체결 200건 뒤부터 세션 평균 금액 × 10 이상(문턱 [U]) · 매수/매도 = 체결 주도 방향(투자자 유형 아님)',
      strength: '체결강도 = KIS 체결 피드 값(그 분의 마지막 체결) · 100 이상이면 매수 우위(키움 0101 정의와 같음)',
      investor: '외국계 = 외국계 증권사 창구 순매수(거래소 외국인 집계 아님) · 프로그램 = 프로그램 매매 순매수(주식 수와 금액 — 금액 단위 = 원, 저장 행으로 잼) · 추정 가집계 = 증권사 장중 입력(잠정, 차수 = KIS 입력 구분 코드 그대로, 시각 = 처음 받은 시각)',
    },
  },
  files: [{ name: 'lake_canonical_flow', path: 'data/lake/canonical (quotes · trade_flow · trade_prints_large · investor_intraday)', status: 'OK', blank_reason: null }],
};

const us = {
  data: {
    market: 'US',
    symbol: 'NVDA',
    session_state: 'CLOSED',
    in_session: false,
    summary: {
      foreign_member_net_qty: null,
      foreign_member_net_qty_blank_reason: '미장은 투자자 유형별 장중 수급 원천이 없음 — 시장이 공개하지 않음',
      program_net_qty: null,
      program_net_qty_blank_reason: '미장은 투자자 유형별 장중 수급 원천이 없음 — 시장이 공개하지 않음',
      cttr_last: null,
      cttr_last_blank_reason: '미장 체결 피드(HDFSCNT0)는 체결강도를 싣지 않음 — 매수·매도 체결량 증분(BIVL/ASVL)으로 본 매수 비율만',
      buy_ratio_session: '0.488100',
      large_buy: 2,
      large_sell: 5,
      large_net: -3,
    },
    investor: { status: 'NOT_IN_MARKET', blank_reason: '미장은 투자자 유형별 장중 수급 원천이 없음 — 시장이 공개하지 않음' },
    strength: {
      status: 'CLOSED',
      status_reason: '정규장 밖(CLOSED) — 2026-10-16 세션의 기록',
      date: '2026-10-16',
      as_of: '2026-10-16T20:00:00.000000Z',
      side_source: 'BIVL_ASVL_DELTA',
      direction_unverified: true,
      columns: ['time', 'cttr', 'buy_volume', 'sell_volume', 'other_volume', 'trades'],
      minutes: minutes(20, false),
      cttr_last: null,
      cttr_last_blank_reason: '미장 체결 피드(HDFSCNT0)는 체결강도를 싣지 않음 — 매수·매도 체결량 증분(BIVL/ASVL)으로 본 매수 비율만',
      buy_ratio_session: '0.488100',
    },
    large_prints: {
      status: 'CLOSED',
      status_reason: '정규장 밖(CLOSED) — 2026-10-16 세션의 기록',
      date: '2026-10-16',
      rule: { floor: '200000', currency: 'USD', relative_multiple: '10', relative_min_prints: 200 },
      counts: { buy: 2, sell: 5, none: 1, net: -3 },
      rows: [{ at: '2026-10-16T19:58:01.000000Z', time: '15:58', price: '182.40', qty: 2400, amount: '437760.00', side: 'SELL', side_source: 'BIVL_ASVL_DELTA', rule: 'FLOOR' }],
      cut: 0,
      streamed: true,
    },
    depth: { status: 'NO_LADDER', date: '2026-10-16', blank_reason: '미장 호가는 1호가만(KIS 무료 범위 — 10단 없음, DESK-1018 §2.4) — 잔량 합계·단 변화 없음' },
    short_volume: { status: 'SOURCE_STOPPED', blank_reason: FINRA_STOPPED },
    gaps: [
      { field: 'investor', code: 'DESK_FLOW_NOT_IN_MARKET', reason: '미장 투자자 유형별(개인·외국인·기관) 장중 수급 — 시장에 공개 1차 원천이 없음(KIS 해외 TR 에 투자자 TR 없음, DESK-1018 §2.4)' },
      { field: 'short_volume', code: 'DESK_FLOW_SOURCE_STOPPED', reason: FINRA_STOPPED },
    ],
    rules: {
      large_print: '대량체결 = 건별 금액(가격 × 수량) ≥ 200000 USD 이거나, 그 세션 체결 200건 뒤부터 세션 평균 금액 × 10 이상(문턱 [U]) · 매수/매도 = 체결 주도 방향(투자자 유형 아님)',
      strength: '미장 매수·매도 = 체결 피드의 매수·매도 누적 체결량 증분(BIVL/ASVL — 방향 해석 [U] 미검증) · 체결강도 칸 없음',
    },
  },
  files: [{ name: 'lake_canonical_flow', path: 'data/lake/canonical (quotes · trade_flow · trade_prints_large · investor_intraday)', status: 'OK', blank_reason: null }],
};

export const FLOW_INTRADAY = { KR: kr, US: us } as const;
