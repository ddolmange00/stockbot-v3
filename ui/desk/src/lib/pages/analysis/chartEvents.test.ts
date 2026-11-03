import { describe, expect, it } from 'vitest';
import type { Bar, ChartOverlays } from '../../data/instrument';
import type { SetupItem } from '../../data/setups';
import { chartEvents, countByKind, declutter } from './chartEvents';

const bar = (date: string, low = 100, high = 110): Bar => ({ date, time: null, open: '105', high: String(high), low: String(low), close: '106', volume: '1000', quality: 'HEALTHY' }) as unknown as Bar;
const bars = ['2026-10-19', '2026-10-20', '2026-10-21', '2026-10-22', '2026-10-23'].map((d) => bar(d));

function setup(over: Partial<SetupItem>): SetupItem {
  return {
    setup: 'A1', timing: 'T', fact_id: null, archetype: null, playbook: null, package: null, scope: null, state: 'READY', state_blank_reason: null, state_at: null,
    state_cause: null, filled_at: null, bucket: null,
    fired: null, shaped: null, formed_at: '2026-10-21', bars_since_formed: 2, start_clipped: false, judged_at: '2026-10-23', eligibility: null,
    eligibility_blank_reason: null, runner_gate: null, runner_gate_blank_reason: null, entry: 139400, invalidation: 134200, hard_stop: 128600, atr: null,
    entry_dist_atr: null, lines: [], boxes: [], pivots: [], runner: null, ...over,
  };
}

function overlays(over: Partial<ChartOverlays>): ChartOverlays {
  return { setups: null, patterns: null, structure: null, range_52w: null, ...over } as unknown as ChartOverlays;
}

describe('chartEvents', () => {
  it('splits live and ended setups and keeps server state words', () => {
    const ov = overlays({
      setups: { items: [setup({}), setup({ setup: 'B2', state: 'EXPIRED', state_at: '2026-10-22', formed_at: '2026-10-19' })] } as ChartOverlays['setups'],
    });
    const { events } = chartEvents({ bars, overlays: ov, marks: [], lotEvents: [], times: null, timezone: 'Asia/Seoul' });
    const n = countByKind(events);
    expect(n.setup).toBe(1);
    expect(n.past).toBe(1);
    const past = events.find((e) => e.kind === 'past')!;
    expect(past.filled).toBe(false);
    expect(past.ended).toBe(true);
    expect(past.state).toBe('만료 10-22');
    const live = events.find((e) => e.kind === 'setup')!;
    expect(live.index).toBe(2);
    expect(live.price).toBe(139400);
    expect(live.lines[0]).toBe('진입 139,400 · 무효 134,200 · 손절 128,600');
  });

  it('체결 뒤 손절선에 닿아 끝난 셋업(11-03 INTC) = 지난 셋업 · 무효 날짜와 까닭 · 체결 봉, 진입 방식 "대기" 문장 없음', () => {
    const ov = overlays({
      setups: {
        items: [
          setup({ setup: 'D4_TRENDLINE_SUPPORT', timing: 'T4', state: 'INVALIDATED', state_at: '2026-10-23', state_cause: 'HARD_STOP_TOUCHED', filled_at: '2026-10-23', formed_at: '2026-10-20' }),
          setup({ setup: 'C4_SUPPORT_ZONE', timing: 'T4', state: 'TRIGGERED', state_at: '2026-10-22', filled_at: '2026-10-22', formed_at: '2026-10-21' }),
          setup({ setup: 'A2_BOX_BREAKOUT', timing: 'T4', state: null, state_at: '2026-10-23', state_cause: 'PRICE_BREAK_UNADJUSTED', state_blank_reason: '판정 뒤 보정 안 된 가격 기준 단절 — 그 뒤 봉은 선과 견줄 수 없음', formed_at: '2026-10-19' }),
          setup({ setup: 'C2_EMA21_PULLBACK', timing: 'T4', state: 'READY', state_at: '2026-10-23', formed_at: '2026-10-22' }),
        ],
      } as ChartOverlays['setups'],
    });
    const { events } = chartEvents({ bars, overlays: ov, marks: [], lotEvents: [], times: null, timezone: 'America/New_York' });
    const by = (title: string) => events.find((e) => e.title === title)!;
    const stopped = by('상승 추세선 지지 반등');
    expect(stopped.kind).toBe('past');
    expect(stopped.ended).toBe(true);
    expect(stopped.filled).toBe(false);
    expect(stopped.state).toBe('무효 10-23 · 손절선 닿음');
    expect(stopped.lines).toContain('진입선 체결 10-23');
    expect(stopped.lines.join(' ')).not.toContain('대기');
    // 체결해 살아 있는 셋업 = 진입 날짜(체결 봉), 진입 방식 문장 없음.
    const held = events.find((e) => e.state === '진입 10-22')!;
    expect(held.kind).toBe('setup');
    expect(held.lines.join(' ')).not.toContain('지정가');
    // 서버가 판정 못 한 상태는 대기가 아니라 판정 불가 — 지난 셋업 쪽.
    const untold = events.find((e) => e.state?.startsWith('판정 불가'))!;
    expect(untold.kind).toBe('past');
    expect(untold.state).toBe('판정 불가 · 10-23부터 판정 뒤 가격 기준 단절');
    // 대기 중인 셋업만 진입 방식을 말한다.
    const ready = events.find((e) => e.state === '대기')!;
    expect(ready.kind).toBe('setup');
    expect(ready.lines).toContain('진입선 지정가로 진입');
  });

  it('places structure breaks at their level with direction, and the 52-week high as a star', () => {
    const ov = overlays({
      structure: { breaks: [{ type: 'CHOCH', depth: 'SWING', direction: 'BEAR', level: '105100', pivot_at: '2026-10-19', pivot_confirmed_at: null, at: '2026-10-20' }] } as unknown as ChartOverlays['structure'],
      range_52w: { sessions: 252, high: '165400', high_date: '2026-10-22', low: '87700', low_date: '2026-06-26', close: null, position_pct: 65.2, blank_reason: null },
    });
    const { events } = chartEvents({ bars, overlays: ov, marks: [], lotEvents: [], times: null, timezone: 'Asia/Seoul' });
    const bos = events.find((e) => e.icon === 'down')!;
    expect(bos.title).toBe('추세 전환(CHoCH) ↓');
    expect(bos.price).toBe(105100);
    expect(bos.tone).toBe('down');
    const star = events.find((e) => e.icon === 'star')!;
    expect(star.index).toBe(3);
    expect(star.state).toBe('지금 52주 범위의 65% 자리');
  });

  it('names an internal break a short-term structure change, never a trend change (OVERHAUL-1103 O-11)', () => {
    const ov = overlays({
      structure: { breaks: [{ type: 'CHOCH', depth: 'INTERNAL', direction: 'BEAR', level: '105100', pivot_at: '2026-10-19', pivot_confirmed_at: null, at: '2026-10-20' }] } as unknown as ChartOverlays['structure'],
    });
    const { events } = chartEvents({ bars, overlays: ov, marks: [], lotEvents: [], times: null, timezone: 'Asia/Seoul' });
    const brk = events.find((e) => e.icon === 'down')!;
    expect(brk.title).toBe('단기 구조 변화 ↓');
    expect(brk.title).not.toContain('추세 전환');
  });

  it('groups same-day disclosures into one bottom-row icon and counts unplaced facts', () => {
    const marks = [
      { id: 'a', date: '2026-10-21', label: '주요사항보고서' },
      { id: 'b', date: '2026-10-21', label: '전환사채 발행', hard: true },
      { id: 'c', date: '2025-01-02', label: '창 밖 공시' },
    ];
    const { events, unplaced } = chartEvents({ bars, overlays: null, marks, lotEvents: [], times: null, timezone: 'Asia/Seoul' });
    expect(events).toHaveLength(1);
    expect(events[0].price).toBeNull();
    expect(events[0].title).toBe('공시 2건');
    expect(events[0].lines).toEqual(['주요사항보고서', '전환사채 발행']);
    expect(events[0].state).toContain('러너 공시 규칙');
    expect(unplaced).toBe(1);
  });

  it('puts runner fills on the trading day in the market time zone', () => {
    const lotEvents = [{ id: 'f1', kind: 'entry' as const, label: '진입', price: 138401, qty: 87, at: '2026-10-22T23:30:00Z' }];
    const { events } = chartEvents({ bars, overlays: null, marks: [], lotEvents, times: null, timezone: 'Asia/Seoul' });
    expect(events[0].index).toBe(4);
    expect(events[0].icon).toBe('buy');
    expect(events[0].title).toBe('진입 87주');
  });
});

describe('declutter', () => {
  it('pushes overlapping icons down in steps and leaves others alone', () => {
    const out = declutter([{ x: 10, y: 10 }, { x: 12, y: 14 }, { x: 13, y: 12 }, { x: 80, y: 10 }]);
    expect(out.map((p) => p.dy)).toEqual([0, 18, 36, 0]);
  });
});
