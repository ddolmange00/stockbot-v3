/**
 * 분봉 지난 쪽 잇기 — 서버 쪽들을 시간 순서로 겹침 없이 잇고, 첫 쪽이 실시간으로 앞으로 밀려도 빈틈이 생기지 않으며,
 * 가격 기준이 다른 쪽은 잇지 않는다.
 */
import { describe, expect, it } from 'vitest';
import type { Bar, ChartCut, ChartData, ChartOverlays } from '../../data/instrument';
import { appendOlder, sliceOlder } from './chartPages';

const bar = (ts: number): Bar => ({ date: '2026-10-08', time: '09:00', open: String(ts), high: String(ts), low: String(ts), close: String(ts), volume: 1, turnover: null, quality: 'HEALTHY' });

function overlays(ts: number[]): ChartOverlays {
  const v = ts.map((t) => t / 10);
  return {
    rule_version: 'r',
    rules: null,
    input_basis: null,
    ma: [{ window: 5, values: v, last: v.at(-1) ?? null, close_vs_pct: null }],
    ema: [],
    bollinger: { window: 20, num_std: 2, lower: v, mid: v, upper: v },
    rsi: null,
    macd: null,
    change_pct: v,
    volume_profile: null,
    vwap: null,
    avwap: [],
    cvd: {
      rule_version: 'c',
      kernel_rule: 'k',
      period: 'SESSION',
      bars: ts.map((t) => ({ basis: 'APPROX' as const, resolution: 'M1', buy: t, sell: 0, other: 0, delta: t, candle: [0, t, 0, t] as [number, number, number, number], fresh: false, coverage_ppm: null, quality: 'HEALTHY', why: null, cause: null })),
      counts: null,
      blank_reason: null,
    },
    swings: null,
    range_52w: null,
    period_returns: null,
    zones: null,
    structure: null,
    patterns: null,
    setups: null,
    edge_stats: null,
    blank_reason: null,
  };
}

/** 서버 한 쪽 — 봉 시작 `ts`, 넘기기 상태, 단절. */
function page(ts: number[], paging: { has_older: boolean; older_cursor: number | null; before?: number | null }, cuts: ChartCut[] = [], revision = 'adj1:a'): ChartData {
  return {
    market: 'KR',
    symbol: '005930',
    tf: 'M1',
    basis: 'COMMITTED_INTRADAY_BAR',
    bars: ts.map(bar),
    bars_blank_reason: null,
    completeness: 'COMPLETE',
    pending_months: [],
    completeness_blank_reason: null,
    bar_count: ts.length,
    total_count: ts.length,
    last_trade_date: '2026-10-08',
    as_of_blank_reason: null,
    received_at: null,
    months_read: [`date-${ts[0]}`],
    unread: [],
    schema_versions: [],
    id_schemes: [],
    timeframes: [],
    timezone: 'Asia/Seoul',
    sessions: ts.map(() => 'REGULAR'),
    row_ts: ts,
    row_sources: ts.map(() => 'LAKE'),
    row_volume_basis: ts.map(() => 'KRX_ONLY'),
    volume_bases: [],
    forming_last: false,
    forming_daily: null,
    rollup_rule: null,
    bar_sessions: null,
    bar_last_trade_date: null,
    session_rule: null,
    overlays: overlays(ts),
    price_basis: { code: 'BACK_ADJUSTED', text: null, policy: null, rule: null, as_of: null, lookahead_risk: false, migrated_volume_unverified: false, overlay_from: null, blank_reason: null },
    factor_revision: revision,
    applied_actions: [],
    cuts,
    cuts_blank_reason: null,
    break_marks: null,
    before: paging.before ?? null,
    has_older: paging.has_older,
    older_cursor: paging.older_cursor,
  };
}

const range = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => from + i);
const cut = (row_ts: number): ChartCut => ({ trade_date: '2026-10-08', row_ts, reason: 'ACTION_WITHOUT_FACTOR', text: null, action_kind: null, ex_date: null });

describe('분봉 지난 쪽 잇기', () => {
  it('쪽을 이으면 한 줄 시간 순서 — 행별 값(봉·시각·세션·겹침 배열)이 함께 붙고 넘기기 상태는 가장 오래된 쪽의 것', () => {
    const first = page(range(200, 300), { has_older: true, older_cursor: 200 });
    const second = page(range(100, 200), { has_older: true, older_cursor: 100, before: 200 }, [cut(150)]);
    const third = page(range(50, 100), { has_older: false, older_cursor: null, before: 100 });
    const held = appendOlder(second, third);
    expect(held).not.toBeNull();
    const all = appendOlder(first, held as ChartData) as ChartData;
    expect(all.row_ts).toEqual(range(50, 300));
    expect(all.bars?.map((b) => Number(b.close))).toEqual(range(50, 300));
    expect(all.bar_count).toBe(250);
    expect(all.sessions?.length).toBe(250);
    expect(all.overlays?.ma[0].values).toEqual(range(50, 300).map((t) => t / 10));
    expect(all.overlays?.bollinger?.upper.length).toBe(250);
    expect(all.overlays?.change_pct.length).toBe(250);
    expect(all.has_older).toBe(false);
    expect(all.older_cursor).toBeNull();
    expect(all.cuts?.map((c) => c.row_ts)).toEqual([150]);
    expect(all.months_read).toEqual(['date-50', 'date-100', 'date-200']);
  });

  it('겹친 봉은 새 쪽 것 하나만 — 같은 시각이 두 번 들어가지 않는다', () => {
    const newer = page(range(200, 300), { has_older: true, older_cursor: 200 });
    const older = page(range(150, 210), { has_older: false, older_cursor: null });
    const all = appendOlder(newer, older) as ChartData;
    expect(all.row_ts).toEqual(range(150, 300));
    expect(new Set(all.row_ts).size).toBe(150);
  });

  it('첫 쪽이 실시간으로 앞으로 밀려도(새 분 30개) 받아 둔 지난 쪽과 사이가 비지 않는다', () => {
    const firstThen = page(range(200, 300), { has_older: true, older_cursor: 200 });
    const olderPage = page(range(100, 200), { has_older: true, older_cursor: 100, before: 200 });
    // 받아 둔 것 = 지난 쪽 + 그때 첫 쪽(화면이 보던 줄 전체가 아니라 지난 쪽만 들고 있어도 같다).
    const held = appendOlder(firstThen, olderPage) as ChartData;
    const firstNow = page(range(230, 330), { has_older: true, older_cursor: 230 });
    const shown = appendOlder(firstNow, sliceOlder(held, 230)) as ChartData;
    expect(shown.row_ts).toEqual(range(100, 330));
    expect(shown.has_older).toBe(true);
    expect(shown.older_cursor).toBe(100);
  });

  it('큰 하루 변동 표지는 두 쪽을 이어도 한 번씩, 잘라 낸 쪽에서는 그 앞 것만', () => {
    const mark = (row_ts: number) => ({ trade_date: '2026-10-08', row_ts, status: 'PENDING_VERIFICATION', text: null, close_ratio: 0.5, verdict: null });
    const newer = { ...page(range(200, 300), { has_older: true, older_cursor: 200 }), break_marks: [mark(250)] };
    const older = { ...page(range(100, 210), { has_older: false, older_cursor: null }), break_marks: [mark(150), mark(205)] };
    const all = appendOlder(newer, older) as ChartData;
    expect(all.break_marks?.map((m) => m.row_ts)).toEqual([150, 250]);
    expect(sliceOlder(all, 200).break_marks?.map((m) => m.row_ts)).toEqual([150]);
  });

  it('가격 기준이 다른 쪽은 잇지 않는다(그사이 계수가 알려짐)', () => {
    const newer = page(range(200, 300), { has_older: true, older_cursor: 200 }, [], 'adj1:b');
    const older = page(range(100, 200), { has_older: false, older_cursor: null }, [], 'adj1:a');
    expect(appendOlder(newer, older)).toBeNull();
  });

  it('빈 지난 쪽(서버가 해독 예산에서 멈춤)은 봉 없이 커서만 옮긴다', () => {
    const newer = page(range(200, 300), { has_older: true, older_cursor: 200 });
    const empty = { ...page([], { has_older: true, older_cursor: 120, before: 200 }), bars: null, row_ts: [] };
    const all = appendOlder(newer, empty) as ChartData;
    expect(all.row_ts).toEqual(range(200, 300));
    expect(all.older_cursor).toBe(120);
    expect(all.has_older).toBe(true);
  });

  it('주봉 쪽도 같은 방식 — 묶인 세션 수·마지막 거래일이 봉과 함께 붙고 잘린다', () => {
    const weekly = (ts: number[], paging: { has_older: boolean; older_cursor: number | null; before?: number | null }): ChartData => ({
      ...page(ts, paging),
      tf: 'W1',
      basis: 'DAILY_BARS_ROLLED_UP',
      timezone: null,
      sessions: null,
      row_sources: null,
      row_volume_basis: null,
      rollup_rule: 'r',
      bar_sessions: ts.map((t) => t % 5),
      bar_last_trade_date: ts.map((t) => `2026-01-${String((t % 28) + 1).padStart(2, '0')}`),
    });
    const newer = weekly(range(200, 300), { has_older: true, older_cursor: 200 });
    const older = weekly(range(120, 200), { has_older: false, older_cursor: null, before: 200 });
    const all = appendOlder(newer, older) as ChartData;
    expect(all.row_ts).toEqual(range(120, 300));
    expect(all.bar_sessions).toEqual(range(120, 300).map((t) => t % 5));
    expect(all.bar_last_trade_date?.length).toBe(180);
    expect(all.bar_last_trade_date?.[0]).toBe(older.bar_last_trade_date?.[0]);
    expect(all.overlays?.ma[0].values).toEqual(range(120, 300).map((t) => t / 10));
    expect(all.has_older).toBe(false);
    const cut = sliceOlder(all, 150);
    expect(cut.bar_sessions).toEqual(range(120, 150).map((t) => t % 5));
    expect(cut.bar_last_trade_date?.length).toBe(30);
  });

  it('CVD 봉도 행별 값처럼 붙고 잘린다(수가 아닌 행)', () => {
    const newer = page(range(200, 300), { has_older: true, older_cursor: 200 });
    const older = page(range(100, 200), { has_older: false, older_cursor: null, before: 200 });
    const all = appendOlder(newer, older) as ChartData;
    expect(all.overlays?.cvd?.bars.map((b) => b?.buy)).toEqual(range(100, 300));
    expect(sliceOlder(all, 150).overlays?.cvd?.bars.length).toBe(50);
    // 지난 쪽에 CVD 가 없으면(옛 서버) 그 봉들은 null — 새 쪽 봉은 그대로.
    const bare = { ...older, overlays: older.overlays && { ...older.overlays, cvd: null } };
    const mixed = appendOlder(newer, bare) as ChartData;
    expect(mixed.overlays?.cvd?.bars[0]).toBeNull();
    expect(mixed.overlays?.cvd?.bars[100]?.buy).toBe(200);
  });

  it('잘라 낸 쪽은 행별 값도 같이 잘린다', () => {
    const p = page(range(100, 200), { has_older: false, older_cursor: null }, [cut(120), cut(180)]);
    const s = sliceOlder(p, 150);
    expect(s.row_ts).toEqual(range(100, 150));
    expect(s.overlays?.ma[0].values.length).toBe(50);
    expect(s.row_sources?.length).toBe(50);
    expect(s.cuts?.map((c) => c.row_ts)).toEqual([120]);
  });
});
