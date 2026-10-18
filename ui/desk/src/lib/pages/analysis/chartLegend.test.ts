/**
 * 차트 범례(트레이딩뷰식) — Rust 생산자 차트 골든(KR 005930)을 그대로 읽어, 켜진 겹침만 줄을 만들고 값은 서버 값 그대로 옮기는가.
 */
import { describe, expect, it } from 'vitest';
import { parseChart } from '../../data/instrument';
import { fixtureInstrument } from '../../fixtures/instrument';
import { INDICATORS, legendRows } from './chartLegend';
import type { OverlayShow } from './CandleChart.svelte';

const chart = parseChart(structuredClone(fixtureInstrument({ kind: 'chart', market: 'KR', symbol: '005930' })));
const ov = chart.data.overlays;
const all = Object.fromEntries(INDICATORS.map((d) => [d.key, true])) as OverlayShow;

describe('차트 범례', () => {
  it('꺼진 겹침은 줄이 없고, 켜진 순서는 지표 창 순서', () => {
    expect(legendRows(ov, {}, null)).toEqual([]);
    const rows = legendRows(ov, all, null);
    const order = INDICATORS.map((d) => d.key);
    const keys = rows.map((r) => r.key);
    expect(keys).toEqual([...keys].sort((a, b) => order.indexOf(a) - order.indexOf(b)));
  });

  it('이동평균 값은 가리킨 봉의 서버 값 — 마지막 봉이 기본, 창마다 테마 색', () => {
    expect(ov && ov.ma.length).toBeTruthy();
    const ma = ov!.ma[0];
    const last = ma.values.length - 1;
    const row = legendRows(ov, { ma: true }, last, '일')[0];
    expect(row.key).toBe('ma');
    expect(row.args).toBe(`${ov!.ma.map((m) => m.window).join('·')}일`);
    expect(row.values[0].color).toBe(`var(--ma-${ma.window}, var(--ink2))`);
    const v = ma.values[last];
    expect(row.values[0].text).toBe(v === null ? '—' : v.toLocaleString('en-US', { maximumFractionDigits: Math.abs(v) >= 1000 ? 0 : 2 }));
    // 범위 밖 봉 = 값 없음(지어내지 않음)
    expect(legendRows(ov, { ma: true }, 10_000)[0].values.every((x) => x.text === '—')).toBe(true);
  });

  it('지지·저항 존은 가장 가까운 위·아래 한 개씩과 개수', () => {
    const z = ov?.zones;
    if (!z || !(z.supports.length || z.resistances.length)) return;
    const row = legendRows(ov, { zones: true }, null)[0];
    expect(row.args).toBe(`위 ${z.resistances.length} · 아래 ${z.supports.length}`);
    if (z.supports[0]) expect(row.values.some((x) => x.text.startsWith('지지 '))).toBe(true);
  });

  it('세션 VWAP · 앵커드 VWAP 은 그 봉의 서버 값, 고른 봉 앵커는 굵게 — CVD 는 가격 범례에 줄이 없다(아래 칸 이름표)', () => {
    if (!ov) return;
    const n = ov.ma[0]?.values.length ?? 0;
    const line = Array.from({ length: n }, (_, i) => 100 + i);
    const withV = {
      ...ov,
      vwap: { rule_version: 'v', source: 'HLC3', resolution: 'M1', session: { values: line, upper_1: line, lower_1: line, upper_2: line, lower_2: line }, session_blank_reason: null, sessions: [] },
      avwap: [
        { anchor_kind: 'PICKED' as const, anchor_at: '2026-10-01', anchor_at_blank_reason: null, anchor_ts: 1, runner_label: null, basis: 'D1_PROXY', source: 'HL2_SPREAD', series: line, series_blank_reason: null, last: line.at(-1) ?? null, bars: n },
        { anchor_kind: 'EARNINGS' as const, anchor_at: null, anchor_at_blank_reason: '원천 없음', anchor_ts: null, runner_label: null, basis: 'D1_PROXY', source: 'HL2_SPREAD', series: null, series_blank_reason: '원천 없음', last: null, bars: null },
      ],
    };
    const [vwap] = legendRows(withV, { vwap: true }, 0);
    expect(vwap.values[0].text).toBe('100');
    const [avwap] = legendRows(withV, { avwap: true }, 0);
    expect(avwap.values).toEqual([{ text: '고른 봉 2026-10-01 100', strong: true }]);
    expect(legendRows(withV, { cvd: true }, 0)).toEqual([]);
  });

  it('겹침 값이 없으면 줄을 만들지 않는다(사유는 지표 창)', () => {
    expect(legendRows(null, all, null)).toEqual([]);
  });
});
