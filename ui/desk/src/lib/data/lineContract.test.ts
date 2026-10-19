/**
 * 줄 기반 주문 창의 읽기 모형(T2 계약 10-19) — 계약 문장으로 만든 견본(골든이 오기 전): 로트 `lines` · 매도 자리 `lots[]` · 손절 줄 칸 ·
 * 미리보기 `risk.lines` · `tick_table`. 칸이 없는 그 전 서버는 null · 빈 목록.
 */
import { describe, expect, it } from 'vitest';
import { parseLotLines } from './lotLines';
import { parseTickTable, tickMove } from '../pages/analysis/orderPreview';

const lines = {
  line_qty: '60',
  breakeven_price: '69720',
  breakeven_basis: 'HELD_AND_LEGS',
  legs: [
    { n: 1, price: '69500', qty: '30', filled: '30', state: 'FILLED', who: 'PERSON', carried: false, intent_id: 'i1', ended_cause: null },
    { n: 2, price: '68800', qty: '30', filled: '0', state: 'PLANNED', who: 'PERSON', carried: true, intent_id: null, ended_cause: null },
    { n: 3, price: '68000', qty: '10', filled: '0', state: 'PLANNED', who: 'SYSTEM', carried: false, intent_id: null, ended_cause: null },
  ],
  stop_lines: [
    { n: 1, price: '69100', qty: '30', floor: '69100', state: 'STOP', sells_now: false, selling: false, pnl_at_line: '-15000', pnl_at_line_nav_bp: -8, pnl_at_line_r_bp: -500 },
    { n: 2, price: '70600', qty: '30', floor: '70600', state: 'BREAKEVEN', sells_now: false, selling: false, pnl_at_line: '24000', pnl_at_line_nav_bp: 12, pnl_at_line_r_bp: 800 },
  ],
  tp_lines: [{ n: 1, price: '73400', qty: '60', status: 'RESTING', status_reason: null, intent_id: 'i9', pnl_at_line: '220000', pnl_at_line_nav_bp: 110, pnl_at_line_r_bp: 7300 }],
  tp_resting: 1,
  invalidation: { price: '67900', qty: '60', judged: { date: '2026-10-19', price: '71200', broken: false } },
  exit_all: { stops: { pnl: '9000', nav_bp: 4, r_bp: 300 }, tps: { pnl: '220000', nav_bp: 110, r_bp: 7300 }, basis: 'HELD_AND_LEGS', nav: '20000000', r_unit: '300000' },
};

describe('로트 줄(lines)', () => {
  it('계약의 칸을 그대로 — 손절/본절 · 바닥 · 줄마다 손익 · 무효 판정 · 다 나가면', () => {
    const l = parseLotLines(lines, '$.lines');
    expect(l?.breakeven_price).toBe('69720');
    expect(l?.breakeven_basis).toBe('HELD_AND_LEGS');
    expect(l?.legs.map((g) => [g.state, g.who, g.carried])).toEqual([
      ['FILLED', 'PERSON', false],
      ['PLANNED', 'PERSON', true],
      ['PLANNED', 'SYSTEM', false],
    ]);
    expect(l?.stop_lines.map((s) => [s.state, s.floor, s.pnl_at_line_nav_bp])).toEqual([
      ['STOP', '69100', -8],
      ['BREAKEVEN', '70600', 12],
    ]);
    expect(l?.tp_lines[0].status).toBe('RESTING');
    expect(l?.tp_resting).toBe(1);
    expect(l?.invalidation?.judged?.broken).toBe(false);
    expect(l?.exit_all?.stops?.pnl).toBe('9000');
  });

  it('그 전 서버(칸 없음) = null, 빈 칸은 그 사유', () => {
    expect(parseLotLines(undefined, '$.lines')).toBeNull();
    const blank = parseLotLines({ ...lines, breakeven_price: null, breakeven_price_blank_reason: '체결 전 — 본절가 없음', exit_all: null, exit_all_blank_reason: 'NAV 지난 값' }, '$.lines');
    expect(blank?.breakeven_price).toBeNull();
    expect(blank?.breakeven_price_blank_reason).toContain('체결 전');
    expect(blank?.exit_all_blank_reason).toBe('NAV 지난 값');
  });

  it('모르는 상태 어휘는 계약 위반', () => {
    expect(() => parseLotLines({ ...lines, stop_lines: [{ ...lines.stop_lines[0], state: 'TRAIL' }] }, '$.lines')).toThrow();
    expect(() => parseLotLines({ ...lines, legs: [{ ...lines.legs[0], who: 'BOT' }] }, '$.lines')).toThrow();
  });
});

describe('호가 단위 표(tick_table)', () => {
  const kr = parseTickTable(
    { market: 'KR', bands: [{ from: '0', step: '1' }, { from: '2000', step: '5' }, { from: '5000', step: '10' }, { from: '20000', step: '50' }, { from: '50000', step: '100' }, { from: '200000', step: '500' }, { from: '500000', step: '1000' }] },
    '$.tick_table',
  );
  const us = parseTickTable({ market: 'US', bands: [{ from: '0', step: '0.0001' }, { from: '1', step: '0.01' }] }, '$.tick_table');

  it('올림 = 그 구간 단위, 내림 = 아래 구간 단위(경계 가격)', () => {
    expect(tickMove(kr, '72500', 1)).toBe('72600');
    expect(tickMove(kr, '72,500', -1)).toBe('72400');
    expect(tickMove(kr, '50000', -1)).toBe('49950');
    expect(tickMove(kr, '49950', 1)).toBe('50000');
    expect(tickMove(us, '187.50', 1)).toBe('187.51');
    expect(tickMove(us, '1.00', -1)).toBe('0.9999');
    // 단위 밖 가격은 단위로 맞춰 옮긴다.
    expect(tickMove(kr, '72530', 1)).toBe('72600');
    expect(tickMove(kr, '72530', -1)).toBe('72500');
    expect(tickMove(null, '100', 1)).toBeNull();
    expect(tickMove(kr, '', 1)).toBeNull();
  });
});
