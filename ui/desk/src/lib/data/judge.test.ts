import { describe, expect, it } from 'vitest';
import { freezeOf, groupJudge, parseJudgeRow, rungCounts } from './judge';

// 서버 analysis/bot.rs judge_json — 로트 하나의 기계 행들(판단 층 효과기 전: last 없음 · waiting 빈 목록).
const base = {
  entity_kind: 'LOT',
  entity_id: 'KR-SHADOW-1:lot:A',
  account_id: 'KR-SHADOW-1',
  instrument_id: '005930',
  state_args: {},
  memory: { values: {}, frozen: {}, recorded: {} },
  last: null,
  last_blank_reason: '판단 층이 이 기계의 마지막 결정을 아직 남기지 않음',
  waiting: [],
  table_hash: 'a'.repeat(64),
  decided_at: '2026-10-15T01:00:00.000000Z',
};
const rows = [
  { ...base, machine: 'gate.freeze', state: 'Frozen', state_args: { filing: '2026101500001', receipt_date: '2026-10-14', title: '감자 결정', category: 'capital_reduction', severity: 3, source: 'dart_list_poll' } },
  { ...base, machine: 'ladder', state: 'Ladder', state_args: { rungs: [{ state: 'Planned' }, { state: 'Filled' }, { state: 'Planned' }] } },
  { ...base, machine: 'pm', state: 'Live' },
  { ...base, machine: 'exit', state: 'Holding' },
].map((r, i) => parseJudgeRow(r, `$.judge[${i}]`));

describe('봇 판단 표(G13)', () => {
  it('대상마다 묶고 관리 → 청산 → 사다리 → 동결 순서', () => {
    const groups = groupJudge(rows);
    expect(groups).toHaveLength(1);
    expect(groups[0].rows.map((r) => r.machine)).toEqual(['pm', 'exit', 'ladder', 'gate.freeze']);
    expect(groups[0].rows[0].last).toBeNull();
    expect(groups[0].rows[0].last_blank_reason).toContain('아직 남기지 않음');
  });

  it('동결은 gate.freeze 가 Frozen 일 때 그 공시와 함께, 사다리는 다리 상태별 개수', () => {
    expect(freezeOf(rows)).toMatchObject({ title: '감자 결정', receipt_date: '2026-10-14', category: 'capital_reduction', severity: 3 });
    expect(freezeOf(rows.map((r) => (r.machine === 'gate.freeze' ? { ...r, state: 'Clear', state_args: {} } : r)))).toBeNull();
    const ladder = rows.find((r) => r.machine === 'ladder');
    expect(ladder && rungCounts(ladder)).toEqual([
      { state: 'Planned', count: 2 },
      { state: 'Filled', count: 1 },
    ]);
  });
});
