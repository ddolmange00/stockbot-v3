import { describe, expect, it } from 'vitest';
import { levelsOf } from './view';
import type { ScenarioCard } from '../../data/instrument';
import type { PositionRow } from '../../data/runtime';

const card = (slot: string, entry: string, stop: string, target: string | null = null): ScenarioCard =>
  ({ slot, candidate: { scenario: { entry, stop, target } } }) as unknown as ScenarioCard;
const position = (id: string, avg: string, stop: string): PositionRow =>
  ({ position_id: id, avg_price: avg, stop, tp1_guard: null, tp_lines: null }) as unknown as PositionRow;

describe('levelsOf — one card at a time (정민님 10-25)', () => {
  const cards = [card('A', '11.95', '11.56', '13.00'), card('B', '11.95', '11.56'), card('C', '10.82', '10.26')];

  it('draws only the first card with a scenario when nothing is held', () => {
    const levels = levelsOf(cards, []);
    expect(levels.map((l) => l.key)).toEqual(['A:entry', 'A:stop', 'A:target']);
  });

  it('draws no plan card while a lot is held: the stop on the chart is the lot’s own', () => {
    const levels = levelsOf(cards, [position('p1', '11.92', '11.01')]);
    expect(levels.filter((l) => l.tone === 'stop').map((l) => l.price)).toEqual(['11.01']);
    expect(levels.some((l) => l.tone === 'entry')).toBe(false);
  });

  it('skips a card without a scenario', () => {
    const empty = { slot: 'A', candidate: { scenario: null } } as unknown as ScenarioCard;
    expect(levelsOf([empty, cards[1]], []).map((l) => l.key)).toEqual(['B:entry', 'B:stop']);
  });
});
