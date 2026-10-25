import { describe, expect, it } from 'vitest';
import { bpText, deviationText, orderPreviewPath, parseOrderPreview, rateText, rText, trimDecimal } from './orderPreview';

// 서버 `analysis/order_preview.rs` `read()` 의 v2 모양 — 빈 칸 사유는 {code,cause,text} 로 오고 가드가 문장으로 바꾼다.
// 값이 null 인 칸에만 `<칸>_blank_reason` 이 붙는다(`blank::reason_nulls`).
const sizing = {
  basis: 'CASH_PCT',
  pct_bp: 5000,
  amount: null,
  amount_blank_reason: { code: 'NOT_APPLICABLE', text: 'qty_basis AMOUNT 일 때만' },
  capacity: { amount: '1000000', unit: 'KRW', source: 'LEDGER_CASH', as_of: '2026-10-18T00:30:00.000000Z' },
  capacity_blank_reason: null,
  qty: '7',
  notional: '490000',
  fee: '74',
  cash_needed: '490074',
  pct_bp_effective: 4900,
  steps: [
    { pct_bp: 1000, qty: '1', cash_needed: '70011' },
    { pct_bp: 2500, qty: '3', cash_needed: '210032' },
    { pct_bp: 5000, qty: '7', cash_needed: '490074' },
    { pct_bp: 10000, qty: '14', cash_needed: '980147' },
  ],
  min_amount: '70011',
  limits_applied: [{ code: 'INSUFFICIENT_BUYING_POWER', qty_cap: '14' }],
  limits_scope: '사전 검사 11: 장부 현금 − 예약(수수료 포함) · ₩1억 이상은 창의 두 번째 확인(confirm_high_value)',
  deviation: {
    bp: 0,
    ticks: 0,
    ticks_capped: false,
    needs_confirm: false,
    basis: 'BEST_ASK',
    quote: '70000',
    observed_at: '2026-10-18T00:31:00.000000Z',
    confirm_at: { bp: 300, ticks: 10 },
  },
  deviation_blank_reason: null,
  sized_at: '2026-10-18T00:31:02.000000Z',
};

const data = {
  market: 'KR',
  symbol: '005930',
  account_id: 'KR-PAPER-1',
  lane: 'PAPER',
  order_type: 'LIMIT',
  inputs: {
    side: 'BUY',
    price: '70000',
    qty: null,
    qty_blank_reason: { code: 'NOT_APPLICABLE', text: '요청에 qty 없음' },
    qty_basis: 'CASH_PCT',
    position_id: null,
    position_id_blank_reason: { code: 'NOT_APPLICABLE', text: '요청에 position_id 없음' },
    playbook: null,
    playbook_blank_reason: { code: 'NOT_APPLICABLE', text: '요청에 playbook 없음' },
    stop_line: null,
    stop_line_blank_reason: { code: 'NOT_APPLICABLE', text: '요청에 stop_line 없음' },
  },
  tick: { size: '100', aligned: true, down: '70000', up: '70000' },
  tick_blank_reason: null,
  band: null,
  band_blank_reason: { code: 'UNJUDGEABLE', cause: 'NO_REFERENCE_CLOSE', text: '직전 개장일 완료 일봉 없음' },
  fee: { amount: '74', currency: 'KRW', one_fill: true },
  fee_blank_reason: null,
  broker_cash: null,
  broker_cash_blank_reason: { code: 'UNJUDGEABLE', text: '집행 상태 파일 없음 — 집행 미기동' },
  broker_limits: null,
  broker_limits_blank_reason: { code: 'NOT_APPLICABLE', text: '토스 실거래 계좌만' },
  chase_limit: {
    price: '72100',
    upper_limit: null,
    at_upper: false,
    cap_ppm: 30000,
    cap_pct: 3,
    package: 'HUMAN_MANUAL',
    estimate: true,
    basis: { kind: 'BEST_ASK', ask: '70000', observed_at: '2026-10-18T00:31:00.000000Z', source: '수집기 실시간 호가의 매도 1호가 × (1 + 추격 상한)' },
  },
  chase_limit_blank_reason: null,
  sizing,
  playbook_zone: null,
  playbook_zone_blank_reason: { code: 'NOT_APPLICABLE', text: '관리 방식이 플레이북(눌림 · 돌파)이 아님 — 무효선 X 없음' },
  buying_power_rule: '매수 금액(수량 × 지정가 + 수수료) ≤ 장부 현금 − 예약 — 사전 검사 11',
  gaps: [],
};

const envelope = (d: unknown, schema = 'ui.order_preview.v2') => ({
  schema,
  snapshot_id: '0123456789abcdef',
  generated_at: '2026-10-18T00:31:02Z',
  source: { kind: 'COMPOSITE', files: [] },
  data: d,
});

describe('주문 미리보기(ui.order_preview.v2 — 지정가만)', () => {
  it('v1 응답은 받지 않는다(옛 서버 · 시장가 칸이 있는 계약)', () => {
    expect(() => parseOrderPreview(envelope(data, 'ui.order_preview.v1'))).toThrow();
  });

  it('주문 문 판정(door) — 러너 문 규칙의 서버 판정 그대로, 그 전 서버 · 사유 있는 null 은 null(G2-T3 L5 — 화면은 판정하지 않음)', () => {
    expect(parseOrderPreview(envelope(data)).data.door).toBeNull();
    const refused = { ...data, door: { verdict: 'REFUSED', code: 'BELOW_INVALIDATION', text: '지정가가 보유 로트의 손절(무효화선) 이하 — 무효화선 아래로는 더 사지 않음(러너가 거부)', detail: 'the price 68000 is not above lot-1 stop 68000' } };
    const d = parseOrderPreview(envelope(refused)).data;
    expect(d.door?.verdict).toBe('REFUSED');
    expect(d.door?.code).toBe('BELOW_INVALIDATION');
    const unread = parseOrderPreview(envelope({ ...data, door: null, door_blank_reason: { code: 'UNJUDGEABLE', text: '러너 장부를 읽지 못함' } })).data;
    expect(unread.door).toBeNull();
    expect(unread.door_blank_reason).toContain('장부');
    expect(() => parseOrderPreview(envelope({ ...data, door: { verdict: 'MAYBE', code: null, text: '?', detail: null } }))).toThrow();
  });

  it('위험 R 합계(sizing.qty_at_r, T2 계약 10-19) — 차수마다 수량 그대로, 그 전 서버는 빈 목록, 못 정한 R 은 사유', () => {
    expect(parseOrderPreview(envelope(data)).data.sizing.qty_at_r).toEqual([]);
    const sizing = {
      ...(data.sizing as Record<string, unknown>),
      qty_at_r: [
        { r_bp: 5000, total_qty: '15', legs_qty: ['3', '6', '6'] },
        { r_bp: 10000, total_qty: null, legs_qty: [], total_qty_blank_reason: 'NAV 지난 값' },
      ],
    };
    const q = parseOrderPreview(envelope({ ...data, sizing })).data.sizing.qty_at_r;
    expect(q[0]).toEqual({ r_bp: 5000, total_qty: '15', legs_qty: ['3', '6', '6'], blank_reason: null });
    expect(q[1].total_qty).toBeNull();
    expect(q[1].blank_reason).toBe('NAV 지난 값');
  });

  it('응답의 주문 방식은 LIMIT 상수 — 다른 값이면 계약 위반', () => {
    expect(parseOrderPreview(envelope(data)).data.order_type).toBe('LIMIT');
    expect(() => parseOrderPreview(envelope({ ...data, order_type: 'MARKET' }))).toThrow();
  });

  it('현금 비율 매수의 수량 · 금액 · 눈금 · 상한 · 호가 거리는 서버 값 그대로', () => {
    const s = parseOrderPreview(envelope(data)).data.sizing;
    expect(s.basis).toBe('CASH_PCT');
    expect(s.pct_bp).toBe(5000);
    expect(s.amount).toBeNull();
    expect(s.capacity).toEqual({ amount: '1000000', unit: 'KRW', source: 'LEDGER_CASH', as_of: '2026-10-18T00:30:00.000000Z' });
    expect([s.qty, s.notional, s.fee, s.cash_needed, s.pct_bp_effective]).toEqual(['7', '490000', '74', '490074', 4900]);
    expect(s.steps?.map((x) => [x.pct_bp, x.qty, x.cash_needed])).toEqual([
      [1000, '1', '70011'],
      [2500, '3', '210032'],
      [5000, '7', '490074'],
      [10000, '14', '980147'],
    ]);
    expect(s.min_amount).toBe('70011');
    expect(s.limits_applied).toEqual([{ code: 'INSUFFICIENT_BUYING_POWER', qty_cap: '14' }]);
    expect(s.limits_scope).toContain('사전 검사 11');
    expect(s.deviation?.needs_confirm).toBe(false);
    expect(s.deviation?.confirm_at).toEqual({ bp: 300, ticks: 10 });
    expect(s.sized_at).toBe('2026-10-18T00:31:02.000000Z');
  });

  it('1주도 안 되는 기준 · 가용을 못 읽음은 null 과 서버 사유(0 으로 바꾸지 않음)', () => {
    const zero = {
      ...sizing,
      pct_bp: 1000,
      qty: null,
      qty_blank_reason: { code: 'NOT_APPLICABLE', cause: 'QTY_ZERO_AT_BASIS', text: '이 기준으로는 1주도 안 됨 — 1주 금액 70011' },
      notional: null,
      notional_blank_reason: { code: 'NOT_APPLICABLE', cause: 'QTY_ZERO_AT_BASIS', text: '이 기준으로는 1주도 안 됨 — 1주 금액 70011' },
      fee: null,
      cash_needed: null,
      pct_bp_effective: null,
    };
    const got = parseOrderPreview(envelope({ ...data, sizing: zero })).data.sizing;
    expect(got.qty).toBeNull();
    expect(got.qty_blank_reason).toContain('1주도 안 됨');
    expect(got.fee_blank_reason).toBeNull();
    const unread = {
      ...sizing,
      capacity: null,
      capacity_blank_reason: { code: 'STALE', cause: 'CASH_STALE', text: '집행이 게시한 현금의 사용 기한이 지남' },
      steps: null,
      steps_blank_reason: { code: 'STALE', cause: 'CASH_STALE', text: '집행이 게시한 현금의 사용 기한이 지남' },
      qty: null,
      qty_blank_reason: { code: 'STALE', cause: 'CASH_STALE', text: '집행이 게시한 현금의 사용 기한이 지남' },
    };
    const u = parseOrderPreview(envelope({ ...data, sizing: unread })).data.sizing;
    expect(u.capacity).toBeNull();
    expect(u.capacity_blank_reason).toContain('사용 기한');
    expect(u.steps).toBeNull();
    expect(u.steps_blank_reason).toContain('사용 기한');
  });

  it('매도 — 가용 = 매도 가능 수량(SHARES), 눈금의 필요 현금은 null 과 그 사유', () => {
    const sell = {
      ...data,
      inputs: { ...data.inputs, side: 'SELL', position_id: 'KR-PAPER-1:lot-1' },
      chase_limit: null,
      chase_limit_blank_reason: { code: 'NOT_APPLICABLE', text: '추격 상한 가격은 매수에만 — 매도는 적은 지정가 그대로' },
      sizing: {
        ...sizing,
        capacity: { amount: '12', unit: 'SHARES', source: 'BOOK_HOLDING_LESS_WORKING_SELLS', as_of: null },
        qty: '6',
        cash_needed: null,
        cash_needed_blank_reason: { code: 'NOT_APPLICABLE', text: '매도는 필요 현금 없음' },
        steps: [{ pct_bp: 1000, qty: '1', cash_needed: null, cash_needed_blank_reason: { code: 'NOT_APPLICABLE', text: '매도는 필요 현금 없음' } }],
        limits_applied: [],
        deviation: { ...sizing.deviation, bp: -40, ticks: 3, basis: 'BEST_BID', quote: '70300' },
      },
    };
    const got = parseOrderPreview(envelope(sell)).data;
    expect(got.inputs.position_id).toBe('KR-PAPER-1:lot-1');
    expect(got.chase_limit).toBeNull();
    expect(got.chase_limit_blank_reason).toContain('매수에만');
    expect(got.sizing.capacity?.unit).toBe('SHARES');
    expect(got.sizing.cash_needed_blank_reason).toBe('매도는 필요 현금 없음');
    expect(got.sizing.steps?.[0].cash_needed_blank_reason).toBe('매도는 필요 현금 없음');
    expect(got.sizing.deviation?.basis).toBe('BEST_BID');
  });

  it('추격 상한(매수) — 상한가에서 멈춤 · 추격 % · 기준 매도 1호가', () => {
    const got = parseOrderPreview(envelope(data)).data.chase_limit;
    expect(got).toMatchObject({ price: '72100', upper_limit: null, at_upper: false, cap_pct: 3, package: 'HUMAN_MANUAL', estimate: true });
    expect(got?.basis.ask).toBe('70000');
    const clamped = parseOrderPreview(envelope({ ...data, chase_limit: { ...data.chase_limit, price: '71500', upper_limit: '71500', at_upper: true } })).data;
    expect(clamped.chase_limit).toMatchObject({ price: '71500', upper_limit: '71500', at_upper: true });
  });

  it('호가 거리의 확인 여부는 반드시 불리언 — 비면 계약 위반(화면이 짐작하지 않음)', () => {
    const bad = { ...data, sizing: { ...sizing, deviation: { ...sizing.deviation, needs_confirm: null } } };
    expect(() => parseOrderPreview(envelope(bad))).toThrow();
    const blank = { ...data, sizing: { ...sizing, deviation: null, deviation_blank_reason: { code: 'UNJUDGEABLE', cause: 'QUOTE_ABSENT', text: '매도 1호가 없음 — 수집기 실시간 호가에 이 종목이 없음' } } };
    const got = parseOrderPreview(envelope(blank)).data.sizing;
    expect(got.deviation).toBeNull();
    expect(got.deviation_blank_reason).toContain('매도 1호가 없음');
  });

  it('플레이북 매수의 존 · 무효선 X(§9-3 X3) — 진입가 종류는 지정가만', () => {
    const zone = {
      playbook: 'PB_PULL',
      x: '66000',
      zone: { lo: '66040', hi: '67100', holds_price: true },
      observed_at: '2026-10-14T06:30:00.000000Z',
      estimate: true,
      entry: { price: '70000', kind: 'LIMIT' },
      below_entry: true,
    };
    const got = parseOrderPreview(envelope({ ...data, playbook_zone: zone, playbook_zone_blank_reason: null })).data;
    expect(got.playbook_zone?.entry).toEqual({ price: '70000', kind: 'LIMIT' });
    expect(() => parseOrderPreview(envelope({ ...data, playbook_zone: { ...zone, entry: { price: '70000', kind: 'MARKET_CEILING' } } }))).toThrow();
    expect(parseOrderPreview(envelope(data)).data.playbook_zone_blank_reason).toContain('플레이북');
  });

  it('토스 실거래 계좌의 증권사 한도 — 값은 그대로, 빈 칸은 그 사유 문장', () => {
    const live = {
      ...data,
      lane: 'LIVE',
      broker_limits: {
        basis: '토스 브로커 뷰가 읽는 계좌(읽기 전용)',
        observed_at: '2026-10-14T06:00:00+00:00',
        stale: false,
        sellable_quantity: '7',
        sellable_quantity_blank_reason: null,
        commission_rate: '0.00015',
        commission_rate_blank_reason: null,
        price_limit: null,
        price_limit_blank_reason: { code: 'UNJUDGEABLE', text: '증권사가 상하한가 조회를 거부함 (HTTP 404)', input: 'GET /api/v1/price-limits', quality: 'stock-not-found' },
      },
      broker_limits_blank_reason: null,
    };
    const got = parseOrderPreview(envelope(live)).data;
    expect(got.broker_limits?.sellable_quantity).toBe('7');
    expect(got.broker_limits?.price_limit_blank_reason).toContain('HTTP 404');
    expect(rateText(got.broker_limits!.commission_rate!)).toBe('0.015%');
  });

  it('서버 칸을 그대로 옮기고 빈 칸은 그 사유 문장', () => {
    const got = parseOrderPreview(envelope(data)).data;
    expect(got.tick).toEqual({ size: '100', aligned: true, down: '70000', up: '70000', prev: null, prev_blank_reason: null, next: null, next_blank_reason: null });
    expect(got.band).toBeNull();
    expect(got.band_blank_reason).toBe('직전 개장일 완료 일봉 없음');
    expect(got.fee?.amount).toBe('74');
    expect(got.broker_cash_blank_reason).toContain('집행 미기동');
    expect(() => parseOrderPreview(envelope({ ...data, lane: 'OTHER' }))).toThrow();
  });

  it('호가 거리 · bp · 끝 0 — 서버 값의 표기만 바꾼다', () => {
    expect(bpText(325)).toBe('3.25%');
    expect(bpText(-40)).toBe('−0.4%');
    expect(bpText(300)).toBe('3%');
    expect(trimDecimal('412.5800')).toBe('412.58');
    expect(trimDecimal('72100')).toBe('72100');
    expect(trimDecimal('1.0000')).toBe('1');
    const base = { ticks_capped: false, needs_confirm: true, aggressive: null, note: null, observed_at: null, confirm_at: { bp: 300, ticks: 10 } };
    expect(deviationText({ ...base, bp: 350, ticks: 25, basis: 'BEST_ASK', quote: '70000' })).toBe('매도 1호가 70000보다 3.5% · 25틱 위');
    expect(deviationText({ ...base, bp: -350, ticks: 25, basis: 'BEST_ASK', quote: '70000' })).toBe('매도 1호가 70000보다 3.5% · 25틱 아래');
    // 매도는 양수 bp = 매수 1호가 아래(바로 체결 쪽).
    expect(deviationText({ ...base, bp: 120, ticks: 12, basis: 'BEST_BID', quote: '412.5000' })).toBe('매수 1호가 412.5보다 1.2% · 12틱 아래');
    expect(deviationText({ ...base, bp: 0, ticks: 0, needs_confirm: false, basis: 'BEST_BID', quote: '70000' })).toBe('매수 1호가 70000 그대로');
    expect(deviationText({ ...base, bp: 9000, ticks: 100000, ticks_capped: true, basis: 'BEST_ASK', quote: '1000' })).toContain('100000틱 이상');
  });
});

describe('R 기준 수량(RISK_R, f67950068 — 미리보기에만)', () => {
  const riskR = {
    r_bp: 5000,
    r_multiple: '0.5',
    r_unit: {
      amount: '200000',
      currency: 'KRW',
      package: 'HUMAN_MANUAL@1.0.0',
      rate: { policy_id: 'SETUP_TYPE_RISK_TIERS_V1', policy_kind: 'SETUP_TYPE_TIERS', policy_name: '셋업 유형별 1R', rate_ppm: 10000, rate_bp: 100, basis_label: '기준(등급 B · 역할 전)', basis_text: '이 값은 진입의 실제 위험이 아님', known_policies: [] },
      grade_step_applied: false,
      sector_role_applied: false,
    },
    nav: { amount: '20000000', currency: 'KRW', source: 'EXECD_BROKER_BALANCE', basis: 'BROKER_TOTAL_EVAL', source_tr: 'VTTC8434R', as_of: '2026-10-18T00:30:00.000000Z' },
    stop_line: '65000',
    stop_distance: '5000',
    loss_budget: '100000',
    loss_at_stop: '100000',
    loss_at_stop_r_bp: 5000,
    loss_at_stop_nav_bp: 50,
    fee_in_loss: false,
    formula: '수량 = ⌊R × 1R ÷ (지정가 − 손절선)⌋',
  };
  const rSizing = { ...sizing, basis: 'RISK_R', pct_bp: null, r_bp: 5000, risk_r: riskR, qty: '20' };
  it('1R · NAV 와 그 시각 · 손절선 거리 · 손실 한도 · 이 수량의 손실을 서버 값 그대로', () => {
    const s = parseOrderPreview(envelope({ ...data, inputs: { ...data.inputs, qty_basis: 'RISK_R' }, sizing: rSizing })).data.sizing;
    expect(s.basis).toBe('RISK_R');
    expect(s.r_bp).toBe(5000);
    expect(s.qty).toBe('20');
    expect(s.risk_r?.r_unit).toMatchObject({ amount: '200000', package: 'HUMAN_MANUAL@1.0.0', grade_step_applied: false, sector_role_applied: false });
    expect(s.risk_r?.r_unit?.rate.basis_label).toBe('기준(등급 B · 역할 전)');
    expect(s.risk_r?.nav).toMatchObject({ amount: '20000000', source: 'EXECD_BROKER_BALANCE', source_tr: 'VTTC8434R', as_of: '2026-10-18T00:30:00.000000Z' });
    expect([s.risk_r?.stop_distance, s.risk_r?.loss_budget, s.risk_r?.loss_at_stop, s.risk_r?.loss_at_stop_r_bp, s.risk_r?.loss_at_stop_nav_bp]).toEqual(['5000', '100000', '100000', 5000, 50]);
    expect(s.risk_r?.fee_in_loss).toBe(false);
  });
  it('R 을 정하지 못하면 null 과 서버 사유(손절선 없음 · NAV 없음 …) — 0 으로 바꾸지 않음', () => {
    const noStop = {
      ...riskR,
      stop_line: null,
      stop_line_blank_reason: { code: 'NOT_APPLICABLE', cause: 'NO_STOP_LINE', text: 'R 기준 수량은 손절선(stop_line)이 있어야 함' },
      stop_distance: null,
      stop_distance_blank_reason: { code: 'NOT_APPLICABLE', cause: 'NO_STOP_LINE', text: 'R 기준 수량은 손절선(stop_line)이 있어야 함' },
      loss_at_stop: null,
      loss_at_stop_blank_reason: { code: 'NOT_APPLICABLE', cause: 'NO_STOP_LINE', text: 'R 기준 수량은 손절선(stop_line)이 있어야 함' },
      loss_at_stop_r_bp: null,
      loss_at_stop_nav_bp: null,
      r_unit: null,
      r_unit_blank_reason: { code: 'UNJUDGEABLE', cause: 'NAV_UNKNOWN', text: '러너가 이 계좌의 자본 기준을 게시하지 않음' },
      nav: null,
      nav_blank_reason: { code: 'UNJUDGEABLE', cause: 'NAV_UNKNOWN', text: '러너가 이 계좌의 자본 기준을 게시하지 않음' },
    };
    const s = parseOrderPreview(
      envelope({ ...data, sizing: { ...rSizing, qty: null, qty_blank_reason: { code: 'NOT_APPLICABLE', cause: 'NO_STOP_LINE', text: 'R 기준 수량은 손절선(stop_line)이 있어야 함' }, risk_r: noStop } }),
    ).data.sizing;
    expect(s.qty).toBeNull();
    expect(s.qty_blank_reason).toContain('손절선');
    expect(s.risk_r?.r_unit).toBeNull();
    expect(s.risk_r?.nav_blank_reason).toContain('자본 기준');
    expect(s.risk_r?.loss_at_stop_r_bp).toBeNull();
  });
  it('다른 기준이면 risk_r 은 null 과 그 사유, 옛 응답(칸 없음)도 null', () => {
    const plain = parseOrderPreview(envelope({ ...data, sizing: { ...sizing, r_bp: null, risk_r: null, risk_r_blank_reason: { code: 'NOT_APPLICABLE', text: 'qty_basis RISK_R 일 때만' } } })).data.sizing;
    expect(plain.risk_r).toBeNull();
    expect(plain.risk_r_blank_reason).toContain('RISK_R');
    expect(parseOrderPreview(envelope(data)).data.sizing.risk_r).toBeNull();
    expect(() => parseOrderPreview(envelope({ ...data, sizing: { ...rSizing, risk_r: { ...riskR, fee_in_loss: null } } }))).toThrow();
  });
  it('주소 — qty_basis=RISK_R · r_bp · stop_line 만(qty · pct_bp · amount 없음), 매수만, 1–100000', () => {
    const path = orderPreviewPath({ market: 'KR', symbol: '005930', account: 'A', side: 'BUY', price: '70000', basis: 'RISK_R', r_bp: 5000, stop_line: '65000', qty: '9', pct_bp: 1000, amount: '1000' });
    expect(path).toContain('qty_basis=RISK_R');
    expect(path).toContain('r_bp=5000');
    expect(path).toContain('stop_line=65000');
    expect(path).not.toMatch(/[?&](qty|pct_bp|amount)=/);
    expect(orderPreviewPath({ market: 'KR', symbol: '005930', account: 'A', side: 'SELL', price: '70000', basis: 'RISK_R', r_bp: 5000 })).not.toContain('qty_basis');
    expect(orderPreviewPath({ market: 'KR', symbol: '005930', account: 'A', side: 'BUY', price: '70000', basis: 'RISK_R', r_bp: 100001 })).not.toContain('r_bp');
    expect(rText(5000)).toBe('0.5R');
    expect(rText(12500)).toBe('1.25R');
    expect(rText(10000)).toBe('1R');
  });
});

describe('5be401b54 — 호가 한 칸 · 기본 가격 · 확인 요구 · 손절까지 손실', () => {
  it('tick.prev · next — 가장 낮은 호가의 prev 는 null 과 그 사유', () => {
    const t = parseOrderPreview(envelope({ ...data, tick: { ...data.tick, prev: '69900', next: '70100' } })).data.tick;
    expect([t?.prev, t?.next]).toEqual(['69900', '70100']);
    const low = parseOrderPreview(
      envelope({ ...data, tick: { size: '1', aligned: true, down: '1', up: '1', prev: null, prev_blank_reason: { code: 'NOT_APPLICABLE', text: '이 가격 아래에는 호가 단위가 없음 — 가장 낮은 호가' }, next: '2' } }),
    ).data.tick;
    expect(low?.prev).toBeNull();
    expect(low?.prev_blank_reason).toContain('가장 낮은 호가');
    expect(low?.next).toBe('2');
  });
  it('default_price — 바로 체결되는 쪽 최우선 호가와 원천 · 나이, 없으면 null 과 사유', () => {
    const dp = { price: '70000', side: 'ASK', basis: 'BEST_ASK', source: 'COLLECTOR_LIVE_QUOTE', observed_at: '2026-10-18T00:31:00.000000Z', age_ms: 2000, text: '매도 1호가 — 바로 체결되는 가장 낮은 값' };
    expect(parseOrderPreview(envelope({ ...data, default_price: dp })).data.default_price).toEqual(dp);
    const none = parseOrderPreview(envelope({ ...data, default_price: null, default_price_blank_reason: { code: 'UNJUDGEABLE', cause: 'QUOTE_ABSENT', text: '매도 1호가 없음' } })).data;
    expect(none.default_price).toBeNull();
    expect(none.default_price_blank_reason).toBe('매도 1호가 없음');
    expect(() => parseOrderPreview(envelope({ ...data, default_price: { ...dp, side: 'MID' } }))).toThrow();
  });
  it('deviation — aggressive · note, sizing.deviation_confirm_required 는 서버 값 그대로', () => {
    const resting = { ...sizing.deviation, bp: -500, ticks: 35, aggressive: false, needs_confirm: false, note: '자기 쪽에 걸리는 지정가 — 확인을 묻지 않음' };
    const s = parseOrderPreview(envelope({ ...data, sizing: { ...sizing, deviation: resting, deviation_confirm_required: false } })).data.sizing;
    expect(s.deviation).toMatchObject({ aggressive: false, needs_confirm: false, note: '자기 쪽에 걸리는 지정가 — 확인을 묻지 않음' });
    expect(s.deviation_confirm_required).toBe(false);
    const unmeasured = parseOrderPreview(envelope({ ...data, sizing: { ...sizing, deviation: null, deviation_blank_reason: { code: 'UNJUDGEABLE', text: '매도 1호가 없음' }, deviation_confirm_required: true } })).data.sizing;
    expect(unmeasured.deviation_confirm_required).toBe(true);
    // 옛 응답(칸 없음) = null — 창은 확인을 짐작하지 않는다.
    expect(parseOrderPreview(envelope(data)).data.sizing.deviation_confirm_required).toBeNull();
  });
  const unit = { amount: '200000', currency: 'KRW', package: 'HUMAN_MANUAL@1.0.0', rate: { basis_label: '기준(등급 B · 역할 전)', rate_bp: 100 }, grade_step_applied: false, sector_role_applied: false };
  const nav = { amount: '20000000', currency: 'KRW', source: 'EXECD_BROKER_BALANCE', basis: 'BROKER_TOTAL_EVAL', source_tr: 'VTTC8434R', as_of: '2026-10-18T00:30:00.000000Z', age_ms: 4000, stale: false };
  const risk = {
    stop: { price: '65000', source: 'STOP_LINE', position_id: null, position_id_blank_reason: { code: 'NOT_APPLICABLE', text: '신규 진입의 손절선 — 로트가 아님' } },
    qty: '20',
    qty_source: 'SIZING',
    stop_distance: '5000',
    loss_at_stop: '100245',
    fees: { entry: '126', exit: '119' },
    fee_in_loss: true,
    currency: 'KRW',
    loss_at_stop_nav_bp: 50,
    loss_at_stop_r_bp: 5012,
    loss_at_stop_r: '0.5012',
    nav,
    r_unit: unit,
    stale: false,
    formula: '손절까지 손실 = …',
  };
  it('risk — 손절과 출처 · 수량과 출처 · 손실(수수료 포함) · NAV · R 대비', () => {
    const r = parseOrderPreview(envelope({ ...data, risk })).data.risk;
    expect(r?.stop).toEqual({ price: '65000', source: 'STOP_LINE', position_id: null });
    expect([r?.qty, r?.qty_source, r?.loss_at_stop, r?.loss_at_stop_nav_bp, r?.loss_at_stop_r]).toEqual(['20', 'SIZING', '100245', 50, '0.5012']);
    expect(r?.fees).toEqual({ entry: '126', exit: '119' });
    expect(r?.fee_in_loss).toBe(true);
    expect(r?.nav).toMatchObject({ age_ms: 4000, stale: false });
    expect(r?.stale_cause).toBeNull();
  });
  it('risk — 추가 매수는 추가 뒤 로트 전체(scope · lot 서버 값 그대로, 부호 있는 NAV 대비), 신규는 ORDER 와 lot null + 사유, 옛 서버는 null', () => {
    const lot = { position_id: 'p-1', held_qty: '10', held_cost: '700000', held_avg_price: '70000', held_entry_fee: '105', add_qty: '5', add_entry_fee: '54', qty_after: '15' };
    const add = parseOrderPreview(envelope({ ...data, risk: { ...risk, scope: 'LOT_AFTER_ADD', lot, loss_at_stop: '-9800', loss_at_stop_nav_bp: -4 } })).data.risk;
    expect(add?.scope).toBe('LOT_AFTER_ADD');
    expect(add?.lot).toMatchObject({ held_qty: '10', add_qty: '5', qty_after: '15', held_entry_fee: '105' });
    expect(add?.loss_at_stop_nav_bp).toBe(-4);
    const unread = parseOrderPreview(
      envelope({ ...data, risk: { ...risk, scope: 'LOT_AFTER_ADD', lot: { ...lot, held_entry_fee: null, held_entry_fee_blank_reason: { code: 'UNJUDGEABLE', text: '로트 원장에서 진입 수수료를 읽지 못함', cause: 'DESK_LOT_ENTRY_FEE_UNREAD' } } } }),
    ).data.risk;
    expect(unread?.lot?.held_entry_fee).toBeNull();
    expect(unread?.lot?.held_entry_fee_blank_reason).toContain('진입 수수료');
    const fresh = parseOrderPreview(envelope({ ...data, risk: { ...risk, scope: 'ORDER', lot: null, lot_blank_reason: { code: 'NOT_APPLICABLE', text: '신규 진입 — 이 주문 수량만' } } })).data.risk;
    expect([fresh?.scope, fresh?.lot]).toEqual(['ORDER', null]);
    expect(fresh?.lot_blank_reason).toContain('신규 진입');
    expect(parseOrderPreview(envelope({ ...data, risk })).data.risk?.scope).toBeNull();
    expect(() => parseOrderPreview(envelope({ ...data, risk: { ...risk, scope: 'WHOLE_BOOK' } }))).toThrow();
  });
  it('risk — 지난 NAV 는 stale 과 그 까닭(객체 그대로 온다), 매도 = null 과 사유', () => {
    const stale = { ...risk, nav: { ...nav, age_ms: 31000, stale: true }, stale: true, stale_cause: { code: 'STALE', cause: 'NAV_STALE', text: '증권사 총평가금액을 지금 쓸 수 없음 — execd 가 정한 사용 기한이 지남' } };
    const r = parseOrderPreview(envelope({ ...data, risk: stale })).data.risk;
    expect(r?.stale).toBe(true);
    expect(r?.stale_cause).toEqual({ cause: 'NAV_STALE', text: '증권사 총평가금액을 지금 쓸 수 없음 — execd 가 정한 사용 기한이 지남' });
    const sell = parseOrderPreview(envelope({ ...data, risk: null, risk_blank_reason: { code: 'NOT_APPLICABLE', text: '매도는 위험을 줄임' } })).data;
    expect(sell.risk).toBeNull();
    expect(sell.risk_blank_reason).toContain('매도');
    expect(() => parseOrderPreview(envelope({ ...data, risk: { ...risk, fee_in_loss: 'yes' } }))).toThrow();
  });
  it('risk_r — 수수료 · 손절 출처 · NAV 나이(fee_in_loss true)', () => {
    const rr = {
      r_bp: 5000,
      r_multiple: '0.5',
      r_unit: unit,
      nav,
      stop_line: '65000',
      stop_source: 'LOT_STRUCTURAL_STOP',
      stop_distance: '5000',
      loss_budget: '100000',
      loss_at_stop: '95245',
      fees: { entry: '120', exit: '125' },
      loss_at_stop_r_bp: 4762,
      loss_at_stop_nav_bp: 47,
      fee_in_loss: true,
      formula: '…',
    };
    const s = parseOrderPreview(envelope({ ...data, sizing: { ...sizing, basis: 'RISK_R', r_bp: 5000, risk_r: rr } })).data.sizing.risk_r;
    expect(s?.stop_source).toBe('LOT_STRUCTURAL_STOP');
    expect(s?.fees).toEqual({ entry: '120', exit: '125' });
    expect(s?.fee_in_loss).toBe(true);
    expect(s?.nav?.age_ms).toBe(4000);
  });
});

describe('미리보기 주소(지정가만 — order_type 을 싣지 않음)', () => {
  const base = { market: 'KR', symbol: '005930', account: 'KR-1', side: 'BUY' as const, price: null };
  it('주 수 — 가격 · 수량은 있을 때만', () => {
    expect(orderPreviewPath({ ...base, qty: '3' })).toBe('/api/v1/instrument/order-preview?market=KR&symbol=005930&account=KR-1&side=BUY&qty=3');
    expect(orderPreviewPath({ ...base, basis: 'SHARES', qty: '3', price: '70000' })).toBe(
      '/api/v1/instrument/order-preview?market=KR&symbol=005930&account=KR-1&side=BUY&price=70000&qty=3',
    );
    expect(orderPreviewPath({ ...base, qty: null })).not.toContain('qty');
    expect(orderPreviewPath({ ...base, qty: '3' })).not.toContain('order_type');
  });
  it('현금 비율 — qty_basis=CASH_PCT 와 pct_bp 만(qty 를 싣지 않음), 0 은 수량 없음', () => {
    const got = orderPreviewPath({ ...base, price: '70000', basis: 'CASH_PCT', pct_bp: 2500, qty: '9' });
    expect(got).toContain('qty_basis=CASH_PCT');
    expect(got).toContain('pct_bp=2500');
    expect(got).not.toMatch(/[?&]qty=/);
    expect(orderPreviewPath({ ...base, basis: 'CASH_PCT', pct_bp: 0 })).not.toContain('qty_basis');
  });
  it('금액 — qty_basis=AMOUNT 와 amount 만', () => {
    const got = orderPreviewPath({ ...base, price: '70000', basis: 'AMOUNT', amount: '1000000' });
    expect(got).toContain('qty_basis=AMOUNT');
    expect(got).toContain('amount=1000000');
    expect(got).not.toContain('pct_bp');
  });
  it('로트(position_id) — 매도는 파는 로트, 매수는 추가 매수(stop_line · playbook 을 함께 싣지 않음 — 서버 422)', () => {
    expect(orderPreviewPath({ ...base, side: 'SELL', basis: 'CASH_PCT', pct_bp: 10000, position_id: 'KR-1:lot-9' })).toContain('position_id=KR-1%3Alot-9');
    const add = orderPreviewPath({ ...base, price: '70000', qty: '3', position_id: 'KR-1:lot-9', stop_line: '65000', playbook: 'PB_PULL' });
    expect(add).toContain('position_id=KR-1%3Alot-9');
    expect(add).not.toContain('stop_line');
    expect(add).not.toContain('playbook');
    expect(orderPreviewPath({ ...base, stop_line: '65000' })).toContain('stop_line=65000');
  });
  it('플레이북 매수와 손절선', () => {
    const path = orderPreviewPath({ ...base, price: '70000', qty: '1', playbook: 'PB_PULL', stop_line: '65000' });
    expect(path).toContain('playbook=PB_PULL');
    expect(path).toContain('stop_line=65000');
    expect(orderPreviewPath({ ...base, playbook: 'none' })).not.toContain('playbook');
  });
});
