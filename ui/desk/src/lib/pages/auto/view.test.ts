import { describe, expect, it } from 'vitest';
import { parseCandidateRow } from '../../data/runtime';
import runtimeCandidateKr from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import { heldCount, zeroQty } from './view';

describe('수량 0 열린 로트(검수 G-07)', () => {
  it('서버 10진 문자열이 0 인지만 본다', () => {
    expect(['0', '0.000', '-0', '00'].map(zeroQty)).toEqual([true, true, true, true]);
    expect(['30', '0.5', '10.000'].map(zeroQty)).toEqual([false, false, false]);
  });

  it('보유 칸은 실보유와 진입 대기 로트를 따로 센다', () => {
    expect(heldCount([{ qty: '30' }, { qty: '0' }])).toBe('1 · 진입 대기 로트 1');
    expect(heldCount([{ qty: '30' }])).toBe('1');
    expect(heldCount([])).toBe('0');
    expect(heldCount(null)).toBe('—');
  });
});

describe('무효선 X(검수 G-05)', () => {
  it('시나리오의 structure_floor 를 읽는다 — 키가 없으면(옛 서버) null', () => {
    const raw = structuredClone(runtimeCandidateKr.data.candidate) as Record<string, any>;
    raw.scenario.structure_floor = '995';
    expect(parseCandidateRow(raw, 'c').scenario?.structure_floor).toBe('995');
    delete raw.scenario.structure_floor;
    expect(parseCandidateRow(raw, 'c').scenario?.structure_floor).toBeNull();
  });
});
