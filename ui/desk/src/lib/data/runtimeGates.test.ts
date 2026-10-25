/**
 * 정합 5 러너 게이트 미리보기(`ui.runtime_gates.v1`) 가드 — 주소, 두 시장 견본 통과, "모름"(preview null)을 빈 목록으로 바꾸지 않는가,
 * 판정 갈래마다 그 갈래의 값만 옮기는가, 계약이 어긋나면 멈추는가.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures';
import { ContractError } from './guard';
import { parseRuntimeDetail, runtimePath } from './runtime';
import { parseRuntimeGates } from './runtimeGates';

const env = (market: 'KR' | 'US') => structuredClone(fixtureRuntime('a', { kind: 'gates', market })) as { data: Record<string, unknown> };

describe('ui.runtime_gates.v1', () => {
  it('주소 = /api/v1/runtime/gates?market=', () => {
    expect(runtimePath({ kind: 'gates', market: 'US' })).toBe('/api/v1/runtime/gates?market=US');
  });

  it('두 시장 견본이 가드를 통과한다 — 거절 · 통과 · 미리보기 안 됨, 미장은 모름(null)', () => {
    const kr = parseRuntimeDetail('gates', env('KR'));
    if (kr.schema !== 'ui.runtime_gates.v1') throw new Error(kr.schema);
    const p = kr.data.preview!;
    expect(p.every_s).toBe(15);
    expect(p.session).toBe('2026-10-12');
    expect(p.counts.by_verdict).toEqual({ NOT_PREVIEWED: 1, PASS: 1, REFUSED: 1 });
    const [refused, pass, not] = p.items;
    expect(refused).toMatchObject({ verdict: 'REFUSED', gate: '3', reason: 'SAFETY_DENY', symbol: '005930', sized: null, not_previewed: null });
    expect(refused.condition).toMatch(/^TRUTH_MISSING: /);
    expect(refused.codes).toEqual(['GATE_3', 'SAFETY_DENY', 'TRUTH_MISSING']);
    expect(refused.source_decided_at).toBe('2026-10-12T00:31:00.000000Z');
    expect(pass.verdict).toBe('PASS');
    expect(pass.gate).toBeNull();
    expect(pass.sized).toMatchObject({ qty: 33, limit: '199000', final_mult_ppm: 850000, adv_cap_qty: 41000, ladder_tranches: 3, unobserved: [] });
    expect(pass.sized?.axes_ppm).toEqual([{ axis: 'regime_mult', ppm: '1000000' }, { axis: 'vol_mult', ppm: '850000' }]);
    expect(not.not_previewed).toEqual({ code: 'NO_WAITING_DECISION', why: expect.stringContaining('restart') });
    expect(not.source_decided_at).toBeNull();
    const us = parseRuntimeGates(env('US'));
    expect(us.data.preview).toBeNull();
    expect(us.data.blank_reason).toContain('판정이 기록된 후보 없음');
  });

  it('모르는 판정 갈래는 null(코드는 그대로), 후보 id 가 없으면 계약 위반', () => {
    const wire = env('KR');
    const items = (wire.data.preview as { items: Record<string, unknown>[] }).items;
    (items[0].detail as Record<string, unknown>).outcome = 'SOMETHING_NEW';
    const parsed = parseRuntimeGates(wire).data.preview!.items[0];
    expect(parsed.verdict).toBeNull();
    expect(parsed.gate).toBeNull();
    expect(parsed.codes).toEqual(['GATE_3', 'SAFETY_DENY', 'TRUTH_MISSING']);
    delete items[1].candidate_id;
    expect(() => parseRuntimeGates(wire)).toThrow(ContractError);
  });
});
