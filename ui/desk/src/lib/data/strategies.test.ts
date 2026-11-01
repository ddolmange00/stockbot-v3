/** `ui.strategies.v1` 가드(DESK-1101 §5-7) — 생산자 골든(11-01 배포 세트 · 국장 로트 6), 규칙 줄 · 로트 수 · 판 자리 계약, 주소. */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import { ContractError } from './contracts';
import { parseRuntimeDetail, runtimePath } from './runtime';
import type { StrategiesData } from './strategies';

type Loose = { data: Record<string, unknown> & { strategies: Record<string, unknown>[]; held: Record<string, unknown>[] } } & Record<string, unknown>;

const raw = (): Loose => structuredClone(fixtureRuntime('a', { kind: 'strategies', market: 'KR' })) as Loose;
const parse = (r: unknown) => parseRuntimeDetail('strategies', r).data as StrategiesData;
const row = (d: StrategiesData, key: string) => {
  const hit = [...d.strategies, ...d.held].find((s) => s.key === key);
  if (!hit) throw new Error(`${key} 행 없음`);
  return hit;
};

describe('ui.strategies.v1', () => {
  it('골든 — 지금 판 13 · 옛 판 13, 신규 진입 먼저 · 사람 주문은 관리만으로 끝', () => {
    const d = parse(raw());
    expect(d.market).toBe('KR');
    expect(d.revision).toBe(8);
    expect(d.strategies).toHaveLength(13);
    expect(d.held).toHaveLength(13);
    expect(d.card_grades).toEqual(['A', 'B']);
    expect(d.strategies.filter((s) => s.status === 'NEW_ENTRY')).toHaveLength(12);
    const last = d.strategies.at(-1)!;
    expect(last.strategy_id).toBe('HUMAN_MANUAL');
    expect(last.status).toBe('MANAGE_ONLY');
    expect(last.name).toBe('사람 주문');
    expect(last.status_text).toBe('관리만');
    expect(last.status_note).toContain('사람이 낸 주문');
    expect(d.strategies[0].status_note).toBeNull();
    expect(d.held.every((h) => h.role === 'HELD' && h.status === 'MANAGE_ONLY')).toBe(true);
    // 옛 판은 새 진입이 없어 진입 방식 한 마디가 없다(사유).
    expect(d.held.every((h) => h.entry_word === null && h.entry_word_blank_reason !== null)).toBe(true);
    expect(d.outside).toEqual([]);
  });

  it('규칙 다섯 줄은 서버 문장 그대로 — 찾는 자리의 셋업은 코드로', () => {
    const s = row(parse(raw()), 'S03S_SWING_PULLBACK_BUY@1.9.0');
    expect(s.name).toBe('스윙 눌림 매수');
    expect(s.rules.map((r) => r.label)).toEqual(['찾는 자리', '진입', '손절', '익절·관리', '허용']);
    expect(s.rules.every((r) => r.text !== null && r.blank_reason === null)).toBe(true);
    expect(s.entry_word).toBe('지정가 걸어두기');
    expect(s.setups.map((x) => x.code)).toContain('C2_EMA10_PULLBACK');
    expect(s.rules.find((r) => r.id === 'ADMIT')?.text).toContain('종목 등급 S·A');
  });

  it('보유 — 전략 행은 모든 판의 로트, 옛 판 행은 그 판 로트만 · 나눌 수 없는 손익은 사유', () => {
    const d = parse(raw());
    const s03 = row(d, 'S03S_SWING_PULLBACK_BUY@1.9.0');
    expect(s03.lots).toBe(2);
    expect(s03.unrealized).toBe('801800');
    expect(s03.holdings.map((l) => l.version)).toEqual(['1.6.0', '1.5.0']);
    const s12old = row(d, 'S12_STRUCTURE_PULLBACK@1.4.0');
    expect(s12old.lots).toBe(1);
    expect(s12old.unrealized).toBeNull();
    expect(s12old.unrealized_blank_reason).toContain('종목당 한 행');
    const s09 = row(d, 'S09_VALUE_PULLBACK_BUY@1.9.0');
    expect([s09.lots, s09.waiting]).toEqual([0, 1]);
    expect(s09.holdings[0].held).toBe(false);
    expect(s09.unrealized).toBeNull();
    expect(s09.unrealized_blank_reason).toBeTruthy();
  });

  it('계약 — 문장도 사유도 없는 규칙 줄 · 맞지 않는 로트 수 · 옛 판 자리에 새 판은 계약 불일치', () => {
    const a = raw();
    (a.data.strategies[0].rules as Record<string, unknown>[])[1] = { id: 'ENTRY', label: '진입', text: null };
    expect(() => parse(a)).toThrow(ContractError);
    const b = raw();
    b.data.strategies[0].lots = 99;
    expect(() => parse(b)).toThrow(ContractError);
    const c = raw();
    c.data.held[0].role = 'MEMBER';
    expect(() => parse(c)).toThrow(ContractError);
    const e = raw();
    (e.data.strategies[0].rules as Record<string, unknown>[]).reverse();
    expect(() => parse(e)).toThrow(ContractError);
  });

  it('주소', () => {
    expect(runtimePath({ kind: 'strategies', market: 'US' })).toBe('/api/v1/runtime/strategies?market=US');
  });
});
