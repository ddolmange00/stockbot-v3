/**
 * `ui.scenario_board.v1` 견본 — Rust 표면(`surface_http/runtime/scenario_board.rs`)의 답 모양 그대로(손으로 쓴 견본). Rust 골든이 생기면
 * 그 파일로 바꾼다 — 그 전까지 행 모양은 `scenario_board.rs` 단위 테스트가 고정한다.
 * 국장 = 로트 2(사다리 다리 둘 · 존 지켜봄 / 사다리 없음 · 존 기록 없음) · 후보 3(ARMED · WATCH · TRIGGERED, 만료 이른 순 — 하나는 X 없음).
 * 미장 = 열린 것 없음.
 */

/** 보유 로트의 진입까지 거리 — 체결 전 로트만(서버 사유 객체 모양, 입구에서 문장으로). */
const HELD_NO_DISTANCE = { code: 'NOT_APPLICABLE', text: '보유 중인 로트 — 진입 지정가까지의 거리는 체결 전 로트만' };

const mark = (price: string) => ({
  price,
  source: 'BOOK_MID',
  as_of: '2026-10-16T05:12:00.000000Z',
  age_sec: 8,
  quality: 'OK',
  stale: false,
  status: 'LIVE',
  published_at: '2026-10-16T05:12:03.000000Z',
  blank_reason: null,
});
const dist = (entry: string, entryBp: number, stop: string, stopBp: number) => ({
  entry: { price: entry, distance: null, distance_bp: entryBp },
  stop: { price: stop, distance: null, distance_bp: stopBp },
  target: null,
  basis: 'MARK',
  blank_reason: null,
});
const band = (lo: string, hi: string, id: string) => ({ lo, hi, id, strength_milli: 700, broke_at: null, broke_at_blank_reason: null });

const kr = {
  market: 'KR',
  rows: [
    {
      kind: 'LOT',
      id: 'KR-PAPER-1:lot-7',
      account_id: 'KR-PAPER-1',
      instrument_id: 'KR_000660',
      symbol: '000660',
      name: 'SK하이닉스',
      strategy_id: 'S04_SWING_BREAKOUT',
      state: 'OPEN',
      held: true,
      qty: '5',
      levels: { e: '209000', x: '203000', h: '201500', h_initial: '199000' },
      current: mark('214000'),
      valuation: { unrealized_net: '24100', r_multiple_bp: 5400 },
      zone: { support: band('205000', '207000', 'sup-1'), watch: band('218000', '221000', 'res-1'), touched: false, rev: 3 },
      legs: [
        { kind: 'LADDER', price: '206000', qty: '3', status: 'PLANNED', generation: 0 },
        { kind: 'LADDER', price: '204000', qty: '3', status: 'PLANNED', generation: 0 },
      ],
      entry_distance: null,
      entry_distance_blank_reason: HELD_NO_DISTANCE,
      tp1_guard: null,
      tp1_guard_blank_reason: { code: 'NOT_APPLICABLE', text: 'TP1 절반 손절(guard) 없음 — TP1 전이거나 TP1 기계가 이 로트를 지키지 않음(Waived · Deferred)' },
      tp_lines: { state: 'Set', tp1: '219500', tp2: '226000', tp1_basis: 'STRONG_BAND', tp2_basis: 'SWING_HIGH', covers_lot: false },
    },
    {
      kind: 'LOT',
      id: 'KR-PAPER-1:lot-5',
      account_id: 'KR-PAPER-1',
      instrument_id: 'KR_005930',
      symbol: '005930',
      name: '삼성전자',
      strategy_id: 'S04_SWING_BREAKOUT',
      state: 'OPEN',
      held: true,
      qty: '30',
      levels: { e: '70100', x: null, x_blank_reason: '이 로트는 진입 때 구조 무효선 X 를 얼리지 않음', h: '68000', h_initial: '68000' },
      current: mark('72400'),
      valuation: { unrealized_net: '62300', r_multiple_bp: 9800 },
      zone: null,
      zone_blank_reason: { code: 'NOT_APPLICABLE', text: '존 기계 기록 없음' },
      legs: [],
      entry_distance: null,
      entry_distance_blank_reason: HELD_NO_DISTANCE,
      tp1_guard: { qty: '15', line: '71000', order: null, order_blank_reason: { code: 'NOT_APPLICABLE', text: 'guard 몫의 보호 매도 없음 — guard 선 이탈 전(이탈하면 TP1_GUARD_STOP)' } },
      tp_lines: { state: 'Guarded', tp1: '71500', tp2: '74200', tp1_basis: 'BAND', tp2_basis: 'ATR_CAP', covers_lot: false },
    },
    {
      kind: 'CANDIDATE',
      id: 'cand:KR:035420:S04:1',
      instrument_id: 'KR_035420',
      symbol: '035420',
      name: 'NAVER',
      strategy_id: 'S04_SWING_BREAKOUT',
      structural_scope: 'D1_SETUP_A2_BOX_BREAKOUT_T2',
      state: 'ARMED',
      levels: { e: '171500', x: '166000', h: '164500', target: null, target_blank_reason: '목표가 없음 — 추적 청산' },
      current: mark('168000'),
      distance: dist('171500', 208, '164500', -208),
      wait_label: 'BREAKOUT',
      expiry_at: '2026-10-17T06:30:00.000000Z',
      last_why_not: null,
      last_why_not_blank_reason: '미진입 사유 기록 없음 — 아직 판정하지 않았거나 막힌 적 없음',
    },
    {
      kind: 'CANDIDATE',
      id: 'cand:KR:000270:S04:2',
      instrument_id: 'KR_000270',
      symbol: '000270',
      name: '기아',
      strategy_id: 'S04_SWING_BREAKOUT',
      structural_scope: 'D1_SETUP_C4_SUPPORT_LADDER_T1',
      state: 'WATCH',
      levels: { e: '96500', x: null, x_blank_reason: '이 시나리오는 구조 무효선 X 를 얼리지 않음', h: '94000', target: '104000' },
      current: mark('98300'),
      distance: dist('96500', -183, '94000', -437),
      wait_label: 'PULLBACK',
      expiry_at: '2026-10-20T06:30:00.000000Z',
      last_why_not: 'ENTRY_NOT_TRIGGERED',
    },
    {
      kind: 'CANDIDATE',
      id: 'cand:KR:066570:S04:1',
      instrument_id: 'KR_066570',
      symbol: '066570',
      name: 'LG전자',
      strategy_id: 'S04_SWING_BREAKOUT',
      structural_scope: 'D1_SETUP_A2_BOX_BREAKOUT_T2',
      state: 'TRIGGERED',
      levels: { e: '101000', x: '98000', h: '97000', target: null, target_blank_reason: '목표가 없음 — 추적 청산' },
      current: mark('101200'),
      distance: dist('101000', -20, '97000', -415),
      wait_label: 'BREAKOUT',
      expiry_at: '2026-10-21T06:30:00.000000Z',
      last_why_not: null,
      last_why_not_blank_reason: '미진입 사유 기록 없음 — 아직 판정하지 않았거나 막힌 적 없음',
    },
  ],
  lot_count: 2,
  candidate_count: 3,
  order: '로트(최근 갱신 순) → 후보(만료 이른 순, 같으면 id)',
  gaps: [
    { field: 'next_condition', reason: '다음 조건 한 줄(서버 문장 코드) — 러너가 대기 중인 조건 코드를 게시하지 않음(T1.6·T1.7 계약 뒤)' },
  ],
  row_defects: [],
  blank_reason: null,
};

const us = { ...kr, market: 'US', rows: [], lot_count: 0, candidate_count: 0 };

export const SCENARIO_BOARD = {
  kr: { data: kr, files: [] },
  us: { data: us, files: [] },
};
