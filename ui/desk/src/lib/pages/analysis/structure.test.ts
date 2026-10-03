/**
 * 시장구조 증거(DAT-25, 관측 전용) — 서버 `structure` 블록 가드, 표식·상자 배치, 호버 근거 줄, 존 근거 줄, 토글 기본값.
 * 돌파·스윕·오더블록·FVG 는 서버 값이고 여기서는 그리는 자리만 정한다.
 */
import { describe, expect, it } from 'vitest';
import type { Bar } from '../../data/instrument';
import { parseMarketStructure } from '../../data/structure';
import { migrateShow } from './overlayPrefs.svelte';
import { structureAt, structureBoxes, structureLines, structureMarks, zoneEvidenceLines } from './structure';

const bar = (date: string): Bar => ({ date, open: '100', high: '101', low: '99', close: '100', volume: 0, turnover: null, quality: 'HEALTHY' });
const bars = ['2026-09-21', '2026-09-22', '2026-09-23', '2026-09-24', '2026-09-25', '2026-09-28'].map(bar);

const raw = {
  rule_version: 'market-structure.2026-10-03.1',
  role: 'OBSERVE_ONLY',
  as_of: '2026-09-28',
  params: { internal_len: 5, equal_len: 3, equal_atr: 0.1, fvg_min_atr: 0.1 },
  higher_tf: 'W1',
  higher_tf_blank_reason: null,
  breaks: [
    { type: 'BOS', depth: 'SWING', direction: 'BEAR', level: '898', pivot_at: '2026-09-21', pivot_confirmed_at: '2026-09-22', at: '2026-09-23' },
    { type: 'CHOCH', depth: 'INTERNAL', direction: 'BULL', level: '898', pivot_at: null, pivot_confirmed_at: null, at: '2026-09-25' },
    { type: 'BOS', depth: 'SWING', direction: 'BULL', level: '960', pivot_at: null, pivot_confirmed_at: null, at: '2026-01-02' },
  ],
  sweeps: [{ direction: 'BEAR', level: '1001', pivot_at: '2026-09-21', pivot_confirmed_at: '2026-09-22', at: '2026-09-28', extreme: '1005', levels_swept: 2 }],
  trendline_breaks: [{ direction: 'BULL', level: '950', at: '2026-09-24', slope: -1.5, touches: 3 }],
  equal_levels: [
    { type: 'EQL', lo: '898', hi: '898', first_at: '2026-09-21', second_at: '2026-09-22', confirmed_at: '2026-09-23', taken_at: '2026-09-24' },
    { type: 'EQH', lo: '1000', hi: '1001', first_at: '2026-09-22', second_at: '2026-09-24', confirmed_at: '2026-09-25', taken_at: null },
  ],
  order_blocks: [
    { id: 'ob1', direction: 'BULL', depth: 'INTERNAL', cause: 'CHOCH', state: 'ACTIVE', lo: '848', hi: '861', created_at: '2026-09-22', confirmed_at: '2026-09-25', age_bars: 4, mitigated_at: null },
    { id: 'ob0', direction: 'BEAR', depth: 'SWING', cause: 'BOS', state: 'MITIGATED', lo: '950', hi: '961', created_at: null, confirmed_at: null, age_bars: 300, mitigated_at: '2026-09-24' },
  ],
  fair_value_gaps: [
    { id: 'fvg3', direction: 'BULL', frame: 'W1', state: 'TOUCHED', lo: '1005', hi: '1250', created_at: '2026-09-21', confirmed_at: '2026-09-28', age_bars: 5, touched_at: '2026-09-28' },
  ],
  zone_evidence: [{ zone_id: 'z1', sources: ['bos', 'equal_lows'] }],
  zone_evidence_blank_reason: null,
  counts: { breaks: 3, sweeps: 1, order_blocks: 2 },
  blank_reason: null,
};

describe('시장구조 가드', () => {
  it('서버 블록을 그대로 읽는다', () => {
    const s = parseMarketStructure(raw, '$.structure')!;
    expect(s.role).toBe('OBSERVE_ONLY');
    expect(s.breaks.map((b) => [b.type, b.depth, b.direction])).toEqual([
      ['BOS', 'SWING', 'BEAR'],
      ['CHOCH', 'INTERNAL', 'BULL'],
      ['BOS', 'SWING', 'BULL'],
    ]);
    expect(s.fair_value_gaps[0].frame).toBe('W1');
    expect(s.zone_evidence[0]).toEqual({ zone_id: 'z1', sources: ['bos', 'equal_lows'] });
    expect(s.counts?.breaks).toBe(3);
  });

  it('옛 서버(블록 없음)는 null, 계산 불가는 빈 목록 + 사유', () => {
    expect(parseMarketStructure(null, '$.structure')).toBeNull();
    const blank = parseMarketStructure({ rule_version: 'market-structure.2026-10-03.1', role: 'OBSERVE_ONLY', blank_reason: '시장구조 계산 불가 — x' }, '$.structure')!;
    expect(blank.breaks).toEqual([]);
    expect(blank.order_blocks).toEqual([]);
    expect(blank.blank_reason).toContain('계산 불가');
  });

  it('모르는 종류·숫자 가격은 계약 위반', () => {
    expect(() => parseMarketStructure({ ...raw, breaks: [{ ...raw.breaks[0], type: 'MSS' }] }, '$.structure')).toThrow();
    expect(() => parseMarketStructure({ ...raw, order_blocks: [{ ...raw.order_blocks[0], lo: 848 }] }, '$.structure')).toThrow();
  });
});

describe('시장구조 배치', () => {
  const s = parseMarketStructure(raw, '$.structure')!;

  it('표식 = 보이는 봉의 이벤트만, 하락은 봉 위·상승은 봉 아래, 스윙 깊이만 크게', () => {
    const marks = structureMarks(s, bars);
    expect(marks.map((m) => [m.index, m.above, m.text, m.strong])).toEqual([
      [2, true, 'BOS', true],
      [3, false, '추세선', false],
      [4, false, 'CHoCH', false],
      [5, true, '스윕', false],
    ]);
  });

  it('상자 = 켠 것만 — 오더블록·FVG 는 생성 봉(앞이면 첫 봉)부터 현재, 동일 고저는 넘어선 봉까지', () => {
    expect(structureBoxes(s, bars, {})).toEqual([]);
    const boxes = structureBoxes(s, bars, { events: true, orderBlocks: true, fvg: true });
    expect(boxes.map((b) => [b.kind, b.label, b.from, b.to, b.open])).toEqual([
      ['ob', 'OB↑', 1, 5, true],
      ['ob', 'OB↓', 0, 5, true],
      ['fvg', '주 FVG↑', 0, 5, true],
      ['eq', 'EQL', 0, 3, false],
      ['eq', 'EQH', 1, 5, true],
    ]);
    expect(structureAt(boxes, 2, 855)?.label).toBe('OB↑');
    expect(structureAt(boxes, 0, 855)).toBeNull();
    expect(structureAt(boxes, 4, 898)).toBeNull();
  });

  it('근거 줄은 서버 값을 말로 — 말줄임 없음', () => {
    const boxes = structureBoxes(s, bars, { orderBlocks: true, fvg: true });
    const ob = structureLines(boxes[1]).join('\n');
    expect(ob).toContain('하락 오더블록 · 950–961');
    expect(ob).toContain('300봉 전(보이는 구간 앞)');
    expect(ob).toContain('재방문 2026-09-24');
    expect(structureLines(boxes[2]).join('\n')).toContain('상승 FVG(완료 주봉) · 1,005–1,250');
    expect([...structureLines(boxes[0]), ...structureLines(boxes[2])].join('\n')).not.toMatch(/…|\.\.\./);
  });

  it('존 근거 = 서버 목록 그대로, 없는 존은 빈 줄', () => {
    expect(zoneEvidenceLines(s, 'z1')).toEqual(['구조 근거 BOS 돌파 · 동일 저점(관측 전용)']);
    expect(zoneEvidenceLines(s, 'z9')).toEqual([]);
    expect(zoneEvidenceLines(null, 'z1')).toEqual([]);
  });
});

describe('토글 기본값', () => {
  it('시장구조 토글은 기본 꺼짐 — 옛 저장값에도', () => {
    expect(migrateShow(null)).toMatchObject({ structure: false, orderBlocks: false, fvg: false, zones: true });
    expect(migrateShow({ ma: true, bollinger: false, profile: false, swings: false, zones: true, range: false })).toMatchObject({ structure: false, orderBlocks: false, fvg: false });
    expect(migrateShow({ ma: true, bollinger: false, profile: false, swings: false, zones: true, range: false, fvg: true })).toMatchObject({ fvg: true, structure: false });
  });
});
