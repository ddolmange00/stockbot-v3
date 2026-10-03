/**
 * 지지·저항 존(STR-24) — 서버 `zones` 블록 가드, 상자 배치(시간 구간·진하기·이름표), 호버 근거 줄, 옛 겹침 저장값 이행.
 * 존·순위·상태·강도는 서버 값이고 여기서는 그리는 자리만 정한다.
 */
import { describe, expect, it } from 'vitest';
import type { Bar } from '../../data/instrument';
import { parseZoneList } from '../../data/zones';
import { stackLabels } from './chartPrimitives';
import { migrateShow } from './overlayPrefs.svelte';
import { zoneAlpha, zoneAt, zoneDraws, zoneLines } from './zones';

const bar = (date: string): Bar => ({ date, open: '100', high: '101', low: '99', close: '100', volume: 0, turnover: null, quality: 'HEALTHY' });
const bars = ['2026-09-21', '2026-09-22', '2026-09-23', '2026-09-24', '2026-09-25', '2026-09-28'].map(bar);

const zone = (over: Record<string, unknown>) => ({
  id: 'z1',
  rank: 1,
  origin: 'SWING_LOW',
  role: 'SUPPORT',
  state: 'ACTIVE',
  lo: '98500',
  hi: '99500',
  created_at: '2026-09-22',
  confirmed_at: '2026-09-25',
  confirm_lag_bars: 3,
  age_bars: 4,
  state_since: '2026-09-25',
  broken_at: null,
  flips: 0,
  touches: 4,
  last_reaction: { at: '2026-09-23', direction: 'UP' },
  sources: ['prior_low', 'swing_low'],
  families: 2,
  strength: 6,
  pivots: [{ at: '2026-09-22', kind: 'LOW', price: '98500', confirmed_at: '2026-09-25' }],
  ...over,
});

const raw = {
  rule_version: 'sr-zones.2026-10-03.1',
  per_side: 3,
  as_of: '2026-09-28',
  as_of_close: '100500',
  atr: 2500,
  supports: [zone({}), zone({ id: 'z0', rank: 2, lo: '90000', hi: '91000', created_at: null, age_bars: 300, strength: 1 })],
  resistances: [zone({ id: 'z2', origin: 'SWING_LOW', role: 'RESISTANCE', state: 'FLIPPED', lo: '110000', hi: '111000', state_since: '2026-09-24', flips: 1 })],
  broken: [
    zone({ id: 'z3', role: null, state: 'BROKEN', lo: '95000', hi: '95500', broken_at: '2026-09-24', state_since: '2026-09-24' }),
    zone({ id: 'z4', role: null, state: 'BROKEN', lo: '80000', hi: '80500', broken_at: '2026-01-02', state_since: '2026-01-02' }),
  ],
  counts: { zones: 9, supports: 2, resistances: 1, broken: 2 },
  level_sources: 'D1_ASOF_PRIOR_MA_TRENDLINE',
  blank_reason: null,
};

describe('존 목록 가드', () => {
  it('서버 블록을 그대로 읽는다 — 상태·역할·근거·순서 보존', () => {
    const list = parseZoneList(raw, '$.zones')!;
    expect(list.supports.map((z) => z.id)).toEqual(['z1', 'z0']);
    expect(list.resistances[0].state).toBe('FLIPPED');
    expect(list.broken[0].role).toBeNull();
    expect(list.supports[0].last_reaction).toEqual({ at: '2026-09-23', direction: 'UP' });
    expect(list.counts?.zones).toBe(9);
  });

  it('옛 서버(블록 없음)는 null, 계산 불가는 빈 목록 + 사유', () => {
    expect(parseZoneList(null, '$.zones')).toBeNull();
    const blank = parseZoneList({ rule_version: 'sr-zones.2026-10-03.1', blank_reason: '존 계산 불가 — x' }, '$.zones')!;
    expect(blank.supports).toEqual([]);
    expect(blank.blank_reason).toContain('존 계산 불가');
  });

  it('모르는 상태·숫자 아닌 가격은 계약 위반', () => {
    expect(() => parseZoneList({ ...raw, supports: [zone({ state: 'MAYBE' })] }, '$.zones')).toThrow();
    expect(() => parseZoneList({ ...raw, supports: [zone({ lo: 98.5 })] }, '$.zones')).toThrow();
  });
});

describe('존 상자 배치', () => {
  const list = parseZoneList(raw, '$.zones')!;
  const draws = zoneDraws(list, bars);

  it('지지·저항 = 생성 봉부터 현재까지, 보이는 구간 앞에서 생겼으면 첫 봉부터', () => {
    const s1 = draws.find((d) => d.zone.id === 'z1')!;
    expect([s1.from, s1.to, s1.open, s1.kind, s1.label]).toEqual([1, 5, true, 'support', '지지1']);
    const s2 = draws.find((d) => d.zone.id === 'z0')!;
    expect(s2.from).toBe(0);
    const r = draws.find((d) => d.zone.id === 'z2')!;
    expect(r.label).toBe('저항1·전환');
  });

  it('이탈 = 이탈 봉에서 끝, 이탈 봉이 보이지 않으면 그리지 않는다', () => {
    const b = draws.filter((d) => d.kind === 'broken');
    expect(b.map((d) => [d.zone.id, d.from, d.to, d.open])).toEqual([['z3', 1, 3, false]]);
  });

  it('진하기는 강도를 따라 오르고 상한이 있으며, 이탈은 흐리다', () => {
    expect(zoneAlpha(1, false)).toBeCloseTo(0.06);
    expect(zoneAlpha(6, false)).toBeGreaterThan(zoneAlpha(2, false));
    expect(zoneAlpha(50, false)).toBe(0.26);
    expect(zoneAlpha(9, true)).toBeLessThan(zoneAlpha(1, false));
  });

  it('호버 = 봉·가격이 든 상자, 겹치면 폭이 좁은 것', () => {
    expect(zoneAt(draws, 3, 99_000)?.zone.id).toBe('z1');
    expect(zoneAt(draws, 0, 99_000)).toBeNull();
    expect(zoneAt(draws, 4, 95_200)).toBeNull();
    expect(zoneAt(draws, 2, 95_200)?.kind).toBe('broken');
  });

  it('근거 줄은 출처를 말로, 생성·확정·반응을 그대로 — 말줄임 없음', () => {
    const lines = zoneLines(draws.find((d) => d.zone.id === 'z1')!);
    expect(lines[0]).toBe('지지 1번째 · 98,500–99,500');
    expect(lines.join('\n')).toContain('근거 전일 저가 · 스윙 저점');
    expect(lines.join('\n')).toContain('생성 2026-09-22 · 확정 2026-09-25(3봉 뒤)');
    expect(lines.join('\n')).toContain('마지막 반응 2026-09-23 위로 벗어남');
    expect(lines.join('\n')).not.toMatch(/…|\.\.\./);
    const early = zoneLines(draws.find((d) => d.zone.id === 'z0')!);
    expect(early.join('\n')).toContain('300봉 전(보이는 구간 앞)');
  });
});

describe('이름표·저장값', () => {
  it('이름표는 겹치지 않게 아래로 밀고, 칸을 벗어나면 뺀다', () => {
    const out = stackLabels([{ y: 50 }, { y: 52 }, { y: 53 }, { y: 195 }], 12, 200);
    expect(out.map((o) => o.y)).toEqual([50, 62, 74]);
  });

  it('존 토글이 없던 옛 저장값 → 존 켜고 옛 선 끔, 새 저장값은 그대로', () => {
    expect(migrateShow({ ma: true, bollinger: false, profile: false, swings: true, range: false })).toMatchObject({ zones: true, swings: false });
    expect(migrateShow({ ma: true, bollinger: false, profile: false, swings: true, zones: false, range: false })).toMatchObject({ zones: false, swings: true });
    expect(migrateShow(null)).toMatchObject({ zones: true, swings: false });
  });
});
