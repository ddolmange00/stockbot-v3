/** 미진입 기록 접기(DESK-1018 §3.4) — 이웃한 같은 (후보, 사유 묶음)만 ×N, 순서·값은 그대로. */
import { describe, expect, it } from 'vitest';
import type { NoTradeRow } from '../../data/runtime';
import { foldNoTrades } from './noTradeFold';

const row = (id: string, at: string | null, reasons: string[]): NoTradeRow => ({
  candidate_id: id,
  instrument_id: 'KR:005930',
  symbol: '005930',
  name: null,
  decided_at: at,
  counterfactual: 'ENTRY_NOT_TRIGGERED',
  reasons,
  data_quality: 'HEALTHY',
  missing_condition: null,
  evidence_refs: null,
  outcome: null,
  blank_reason: null,
});

describe('foldNoTrades', () => {
  it('이웃한 같은 후보·같은 사유만 한 줄로 — 처음·마지막 시각', () => {
    const rows = [
      row('a', '2026-10-19T01:30:00Z', ['ENTRY_NOT_TRIGGERED']),
      row('a', '2026-10-19T01:15:00Z', ['ENTRY_NOT_TRIGGERED']),
      row('a', '2026-10-19T01:00:00Z', ['ENTRY_NOT_TRIGGERED']),
      row('b', '2026-10-19T00:55:00Z', ['ENTRY_NOT_TRIGGERED']),
      row('a', '2026-10-19T00:50:00Z', ['ENTRY_NOT_TRIGGERED']),
      row('a', '2026-10-19T00:45:00Z', ['SAFETY_DENY']),
    ];
    const folded = foldNoTrades(rows);
    expect(folded.map((f) => [f.row.candidate_id, f.count])).toEqual([
      ['a', 3],
      ['b', 1],
      ['a', 1],
      ['a', 1],
    ]);
    expect(folded[0]).toMatchObject({ first_at: '2026-10-19T01:00:00Z', last_at: '2026-10-19T01:30:00Z' });
    expect(folded[0].row).toBe(rows[0]);
  });

  it('사유 순서가 다르면 다른 묶음 · 빈 목록은 빈 결과', () => {
    const folded = foldNoTrades([row('a', null, ['X', 'Y']), row('a', null, ['Y', 'X'])]);
    expect(folded.map((f) => f.count)).toEqual([1, 1]);
    expect(foldNoTrades([])).toEqual([]);
  });
});
