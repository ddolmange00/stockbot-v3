/** `ui.scenario_board.v1` 가드(DESK-1018 C7) — 견본, 사유 문장, 다리 · 존, 모르는 kind 거부, 주소. */
import { describe, expect, it } from 'vitest';
import { ContractError } from './contracts';
import { parseRuntimeDetail, runtimePath } from './runtime';
import type { ScenarioBoardData } from './scenarioBoard';
import { fixtureRuntime } from '../fixtures/index';

type Loose = { data: Record<string, unknown> } & Record<string, unknown>;

function raw(market: 'KR' | 'US'): Loose {
  return structuredClone(fixtureRuntime('a', { kind: 'scenarioBoard', market })) as Loose;
}
function data(r: unknown): ScenarioBoardData {
  return parseRuntimeDetail('scenarioBoard', r).data as ScenarioBoardData;
}

describe('ui.scenario_board.v1', () => {
  it('국장 견본 — 로트 먼저, 후보는 만료 이른 순(서버 순서 그대로)', () => {
    const d = data(raw('KR'));
    expect(d.rows.map((r) => r.kind)).toEqual(['LOT', 'LOT', 'CANDIDATE', 'CANDIDATE', 'CANDIDATE']);
    const lot = d.rows[0];
    expect(lot.kind === 'LOT' && lot.legs.map((l) => l.price)).toEqual(['206000', '204000']);
    expect(lot.kind === 'LOT' && lot.zone?.watch?.lo).toBe('218000');
    const bare = d.rows[1];
    expect(bare.levels.x).toBeNull();
    expect(bare.levels.why.x).toContain('얼리지 않음');
    // 서버 사유 객체는 입구에서 문장으로.
    expect(bare.kind === 'LOT' && bare.zone_blank_reason).toBe('존 기계 기록 없음');
    const cand = d.rows[2];
    expect(cand.kind === 'CANDIDATE' && cand.distance?.entry?.distance_bp).toBe(208);
    expect(cand.levels.target).toBeNull();
    expect(cand.levels.why.target).toContain('추적 청산');
    expect(d.gaps.map((g) => g.field)).toEqual(['next_condition', 'tp1_guard']);
  });

  it('미장 견본 — 열린 것 없음', () => {
    const d = data(raw('US'));
    expect(d.rows).toEqual([]);
    expect(d.lot_count + d.candidate_count).toBe(0);
  });

  it('모르는 행 종류는 계약 불일치', () => {
    const r = raw('KR');
    (r.data.rows as Record<string, unknown>[])[0].kind = 'WATCH';
    expect(() => data(r)).toThrow(ContractError);
  });

  it('주소', () => {
    expect(runtimePath({ kind: 'scenarioBoard', market: 'KR' })).toBe('/api/v1/runtime/scenario-board?market=KR');
  });
});
