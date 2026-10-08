/**
 * 관측 태그 가드 — 서버 블록(surface_http/analysis/observed_tags.rs 의 모양)을 그대로 읽는다. 측정 상태·비율·유의는 서버 값,
 * 없는 측정값은 null 로 둔다(0 으로 채우지 않음). 계약이 어긋나면 멈춘다.
 */
import { describe, expect, it } from 'vitest';
import { say } from '../glossary';
import { ContractError } from './guard';
import { parseObservedTags } from './observedTags';

const FACTS = {
  rule: 'observed-tags.2026-10-07.1',
  tags_rule: 'candidate-tags.2026-10-07.1',
  authority: 'OBSERVATION_WEIGHT_0',
  weight_note: '가중 0 관측',
  as_of_session: '2026-10-06',
  admission_delay_minutes: 15,
  items: [
    {
      code: 'SHORT_SURGE_RISK',
      family: 'short_flow',
      source: 'scrin_short',
      edge: {
        status: 'SIGNIFICANT', reason: null, fdr_family: 'base', treat_n: 40, treat_hits: 14, control_n: 900,
        treat_rate: 0.35, control_rate: 0.12, edge: 0.23, p_value: 0.001, q_value: 0.02, significant: true, n_informative: 9,
      },
    },
    {
      code: 'SHORT_COVER_CANDIDATE',
      family: 'unregistered',
      source: 'scrin_short',
      edge: { status: 'NOT_MEASURED', reason: '후보 태그 목록에 없는 태그', fdr_family: null },
    },
  ],
  sources: [
    { id: 'scrin_short', status: 'READ', reason: null, present: 1, undecided: [] },
    { id: 'scan_setup', status: 'UNKNOWN', reason: '오래된 판정', present: 0, undecided: [] },
  ],
  tag_edge: { status: 'READY', reason: null, rule: 'tag-edge.2026-10-07.1', as_of_date: '2026-10-06', forward_rule: '…', hit_threshold_pct: 5, fdr_method: 'bhy', fdr_level: 0.1, generation: 3 },
  refresh_problem: null,
  blank_reason: null,
};

describe('observed_tags', () => {
  it('reads the stored edge as written and leaves absent measurements null', () => {
    const t = parseObservedTags(FACTS, 'body.observed_tags');
    expect(t?.kind).toBe('facts');
    if (t?.kind !== 'facts') return;
    expect(t.items[0].edge).toMatchObject({ status: 'SIGNIFICANT', treatRate: 0.35, controlRate: 0.12, qValue: 0.02, fdrFamily: 'base' });
    expect(t.items[1].edge).toMatchObject({ status: 'NOT_MEASURED', treatRate: null, qValue: null, fdrFamily: null });
    expect(t.sources[1]).toEqual({ id: 'scan_setup', status: 'UNKNOWN', reason: '오래된 판정', present: 0, undecided: [] });
    expect(t.tagEdge).toMatchObject({ status: 'READY', hitThresholdPct: 5, asOfDate: '2026-10-06' });
  });

  it('a blank is its reason; absent is null', () => {
    expect(parseObservedTags({ rule: 'x', blank_reason: '판정 세션을 정할 수 없음' }, 'p')).toEqual({ kind: 'blank', blankReason: '판정 세션을 정할 수 없음' });
    expect(parseObservedTags(undefined, 'p')).toBeNull();
  });

  it('stops on a status or authority the contract does not list', () => {
    expect(() => parseObservedTags({ ...FACTS, authority: 'SELECTION' }, 'p')).toThrow(ContractError);
    const bad = { ...FACTS, items: [{ ...FACTS.items[0], edge: { ...FACTS.items[0].edge, status: 'GOOD' } }] };
    expect(() => parseObservedTags(bad, 'p')).toThrow(ContractError);
  });

  it('every lake tag the server can send has a name on the desk', () => {
    for (const code of ['SHORT_SURGE_RISK', 'SHORT_SURGE_PROXY', 'SHORT_COVER_CANDIDATE', 'SUPPLY_FOREIGN_INST_STREAK', 'SUPPLY_ACCELERATING', 'FUND_QUALITY_STRONG', 'SUE_EARNINGS_PREMIUM', 'SCAN_SETUP_SCANNED', 'SELECT_QUALITY_JUDGED', 'SELECT_QUALITY_TREND_CASH', 'SELECT_QUALITY_HIGH_VALUE', 'SUPPLY_FLOW_JUDGED', 'FUNDAMENTALS_JUDGED']) {
      expect(say('tag', code, '')).not.toBe('');
    }
  });
});
