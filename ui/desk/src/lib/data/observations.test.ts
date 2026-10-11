/**
 * 정합 4 러너 관측(`ui.runtime_observations.v1`) 가드 — 주소, 두 시장 견본 통과, "없음"(빈 배열)과 "모름"(null)을 섞지 않는가,
 * 계약이 어긋나면 멈추는가.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures';
import { ContractError } from './guard';
import { parseObservations } from './observations';
import { parseRuntimeDetail, runtimePath } from './runtime';

const env = (market: 'KR' | 'US') => structuredClone(fixtureRuntime('a', { kind: 'observations', market })) as { data: Record<string, unknown> };

describe('ui.runtime_observations.v1', () => {
  it('주소 = /api/v1/runtime/observations?market=', () => {
    expect(runtimePath({ kind: 'observations', market: 'KR' })).toBe('/api/v1/runtime/observations?market=KR');
  });

  it('두 시장 견본이 가드를 통과하고, 없음([])과 모름(null)을 그대로 옮긴다', () => {
    const kr = parseRuntimeDetail('observations', env('KR'));
    if (kr.schema !== 'ui.runtime_observations.v1') throw new Error(kr.schema);
    expect(kr.data.now?.add_blocks?.map((r) => r.codes)).toEqual([['DISCLOSURE_BLOCK']]);
    expect(kr.data.now?.escalations).toEqual([]);
    expect(kr.data.now?.universe_excluded.map((r) => r.instrument)).toEqual(['005930', '035720']);
    expect(kr.data.recorder?.counts?.failures).toBe(1);
    expect(kr.data.read.truncated).toBe(1);
    const us = parseObservations(env('US'));
    expect(us.data.now?.add_blocks).toBeNull();
    expect(us.data.now?.escalations).toBeNull();
    expect(us.data.recorder).toBeNull();
  });

  it('코드가 없는 행은 빈 목록, kind 가 없는 행은 계약 위반', () => {
    const wire = env('KR');
    const now = wire.data.now as Record<string, Record<string, unknown>[]>;
    now.skipped_drafts[0].codes = null;
    expect(parseObservations(wire).data.now?.skipped_drafts[0].codes).toEqual([]);
    delete now.skipped_drafts[0].kind;
    expect(() => parseObservations(wire)).toThrow(ContractError);
  });
});
