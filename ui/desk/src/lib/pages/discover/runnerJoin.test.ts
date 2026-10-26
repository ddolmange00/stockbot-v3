import { describe, expect, it } from 'vitest';
import type { RunnerCandidateRow } from '../../data/runtime';
import { joinRunnerRows } from './runnerJoin';

const row = (id: string, state = 'OPEN') => ({ candidate_id: id, state }) as unknown as RunnerCandidateRow;

describe('joinRunnerRows', () => {
  it('keeps the topic rows when no full list came', () => {
    const fresh = [row('a')];
    expect(joinRunnerRows(null, fresh)).toBe(fresh);
    expect(joinRunnerRows(null, null)).toBeNull();
  });

  it('lays the fresher topic rows over the full list and puts new ones first', () => {
    const full = [row('b'), row('c'), row('d')];
    const fresh = [row('new'), row('b', 'READY')];
    const out = joinRunnerRows(full, fresh) ?? [];
    expect(out.map((r) => r.candidate_id)).toEqual(['new', 'b', 'c', 'd']);
    expect((out[1] as unknown as { state: string }).state).toBe('READY');
  });

  it('keeps the full list when the topic is not there', () => {
    const full = [row('b')];
    expect(joinRunnerRows(full, null)).toBe(full);
  });
});
