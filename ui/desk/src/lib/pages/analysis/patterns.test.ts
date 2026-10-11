/**
 * 차트 패턴(관측 전용) — 서버 `patterns` 블록 가드, 선·표식 배치, 범례 글, 토글 기본값.
 * 두 선·이탈은 서버 값이고 여기서는 봉 번호로 옮기기만 한다.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/guard';
import type { Bar } from '../../data/instrument';
import { parseChartPatterns } from '../../data/patterns';
import { migrateShow } from './overlayPrefs.svelte';
import { patternDraws, patternLegend, patternMarks } from './patterns';

const bar = (date: string): Bar => ({ date, open: '100', high: '101', low: '99', close: '100', volume: 0, turnover: null, quality: 'HEALTHY' });
const bars = ['2026-09-21', '2026-09-22', '2026-09-23', '2026-09-24', '2026-09-25', '2026-09-28'].map(bar);

const pt = (at: string | null, level: number | null) => ({ at, level });
const raw = {
  rule_version: 'chart-patterns.2026-10-04.1',
  role: 'OBSERVE_ONLY',
  lookback: 60,
  break_pct: 0.5,
  items: [
    {
      code: 'SYM_TRIANGLE',
      engine: 'symmetrical_triangle_engine',
      state: 'BROKEN_DOWN',
      formed_at: '2026-09-24',
      bars_since_formed: 2,
      start_clipped: true,
      upper: { points: [pt('2026-09-21', 110), pt('2026-09-24', 104), pt('2026-09-25', 102)], touches: [pt('2026-09-22', 108)] },
      lower: { points: [pt('2026-09-21', 90), pt('2026-09-24', 96), pt('2026-09-25', 98)], touches: [] },
      break: { at: '2026-09-25', direction: 'DOWN', close: 95.5, line: 98, bars_ago: 1 },
    },
    {
      code: 'PRICE_CHANNEL_UP',
      engine: 'price_channel_engine',
      state: 'ACTIVE',
      formed_at: '2026-09-28',
      bars_since_formed: 0,
      start_clipped: false,
      // 시작 봉이 보이는 봉에 없다 → 그리지 않는다(추측해서 잇지 않음).
      upper: { points: [pt('2026-01-02', 120), pt('2026-09-28', 125), pt('2026-09-28', 125)], touches: [] },
      lower: { points: [pt('2026-01-02', 100), pt('2026-09-28', 105), pt('2026-09-28', 105)], touches: [] },
      break: null,
    },
  ],
  blank_reason: null,
};

describe('차트 패턴 — 서버 값을 그 자리에', () => {
  it('가드: 옛 서버 = null, 일봉 아님 = items null + 사유, 세 점이 아니면 멈춘다', () => {
    expect(parseChartPatterns(undefined, 'p')).toBeNull();
    const blank = parseChartPatterns({ rule_version: 'x', role: 'OBSERVE_ONLY', items: null, blank_reason: '일봉만' }, 'p');
    expect(blank?.items).toBeNull();
    expect(blank?.blank_reason).toBe('일봉만');
    const bad = structuredClone(raw);
    bad.items[0].upper.points.pop();
    expect(() => parseChartPatterns(bad, 'p')).toThrow(ContractError);
    const unknown = structuredClone(raw) as { items: { state: string }[] };
    unknown.items[0].state = 'MAYBE';
    expect(() => parseChartPatterns(unknown, 'p')).toThrow(ContractError);
  });

  it('선: 이름표 → 봉 번호, 보이지 않는 점이 있는 패턴은 뺀다', () => {
    const ps = parseChartPatterns(raw, 'p');
    const draws = patternDraws(ps, bars);
    expect(draws).toHaveLength(1);
    expect(draws[0].upper.map((p) => p.index)).toEqual([0, 3, 4]);
    expect(draws[0].lower.map((p) => p.level)).toEqual([90, 96, 98]);
    expect(draws[0].label).toBe('대칭 삼각형 · 아래로 이탈');
  });

  it('표식: 아래로 이탈 = 이탈 봉 위, 범례 = 형성 봉·이탈 시점', () => {
    const ps = parseChartPatterns(raw, 'p');
    expect(patternMarks(ps, bars)).toEqual([{ index: 4, above: true, text: '대칭 삼각형 ↓' }]);
    expect(patternLegend(ps!.items![0])).toBe('대칭 삼각형 · 아래로 이탈 · 형성 2026-09-24 · 1봉 전 이탈');
    expect(patternLegend(ps!.items![1])).toBe('상승 채널 · 유지 · 형성 2026-09-28');
  });

  it('토글: 셋업 토글이 없던 옛 저장값 = 셋업 켬·패턴 끔(STR-31 §6 기본 전환) · 지수 이동평균 꺼짐', () => {
    const old = { ma: true, bollinger: false, profile: false, swings: false, zones: true, range: false };
    const show = migrateShow(old);
    expect(show.setups).toBe(true);
    expect(show.patterns).toBe(false);
    expect(show.ema).toBe(false);
    // 셋업 토글이 생긴 뒤 저장한 값은 그대로(패턴을 다시 켠 선택을 되돌리지 않는다).
    expect(migrateShow({ ...old, setups: false, patterns: true }).patterns).toBe(true);
  });
});
