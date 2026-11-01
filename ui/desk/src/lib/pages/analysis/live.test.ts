import { describe, expect, it } from 'vitest';
import type { ChartData } from '../../data/instrument';
import { mergeLiveBars, parseLiveMessage, type LiveBar, type LiveMessage } from '../../data/live';
import { extendedRuns } from './chartPrimitives';
import { withLive } from './liveChart';
import { tvSymbol, tvWidgetUrl } from './TradingViewChart.svelte';


describe('일봉의 row_ts 는 쪽 넘기기 자리 — 시간 축이 아니다', () => {
  it('일·주·월봉은 시간 축 없이(거래일), 분봉은 서버 row_ts 그대로', () => {
    const daily = chart({ tf: 'D1', basis: 'COMPLETED_DAILY_BAR', row_ts: [1000, 87_400] });
    expect(withLive(daily, null, [], false).times).toBeNull();
    expect(withLive(chart({ tf: 'W1', row_ts: [1000, 87_400] }), null, [], false).times).toBeNull();
    expect(withLive(chart(), null, [], false).times).toEqual([1000, 1060]);
  });
});

function chart(over: Partial<ChartData> = {}): ChartData {
  return {
    market: 'KR',
    symbol: '005930',
    tf: 'M1',
    basis: 'COMMITTED_INTRADAY_BAR',
    bars: [
      { date: '2026-09-28', time: '09:00', open: '100', high: '100', low: '100', close: '100', volume: 1, turnover: null, quality: 'HEALTHY' },
      { date: '2026-09-28', time: '09:01', open: '101', high: '101', low: '101', close: '101', volume: 1, turnover: null, quality: 'HEALTHY' },
    ],
    bars_blank_reason: null,
    completeness: 'COMPLETE',
    pending_months: [],
    completeness_blank_reason: null,
    bar_count: 2,
    total_count: 2,
    last_trade_date: '2026-09-28',
    as_of_blank_reason: null,
    received_at: null,
    months_read: [],
    unread: [],
    schema_versions: [],
    id_schemes: [],
    timeframes: [],
    timezone: 'Asia/Seoul',
    sessions: ['REGULAR', 'REGULAR'],
    row_ts: [1000, 1060],
    row_sources: ['LAKE', 'LIVE'],
    row_volume_basis: null,
    volume_bases: null,
    forming_last: false,
    forming_daily: null,
    rollup_rule: null,
    bar_sessions: null,
    bar_last_trade_date: null,
    session_rule: null,
    overlays: null,
    price_basis: null,
    factor_revision: null,
    applied_actions: [],
    cuts: null,
    cuts_blank_reason: null,
    break_marks: null,
    before: null,
    has_older: null,
    older_cursor: null,
    ...over,
  };
}

const bar = (ts: number, close: string, session: LiveBar['session'] = 'REGULAR', complete = true): LiveBar => ({
  ts,
  date: '2026-09-28',
  time: '09:02',
  open: close,
  high: close,
  low: close,
  close,
  volume: 5,
  session,
  complete,
});

function message(over: Partial<LiveMessage> = {}): LiveMessage {
  return { market: 'KR', symbol: '005930', timezone: 'Asia/Seoul', listing: null, watch: null, watch_blank_reason: null, quote: null, day_bar: null, bars: [], reload: false, ...over };
}

describe('live view', () => {
  it('parses the server live message and refuses another shape', () => {
    const raw = {
      type: 'live',
      market: 'KR',
      symbol: '005930',
      timezone: 'Asia/Seoul',
      listing: null,
      watch: { state: 'LIVE', tier: 'REST', session: 'AFTER', venue: 'UN', detail: null, watched_since: null, first_price_ms: 178, cached_dates: ['2026-09-28'], updated_at: null },
      watch_blank_reason: null,
      quote: {
        session: 'AFTER', venue: 'UN', source: 'KIS_REST', price: '270000', prev_close: '285500', change: '-15500', change_pct: -5.43,
        day_open: null, day_high: null, day_low: null, day_volume: 1, bid: '269500', ask: '270000', bid_size: 1, ask_size: 2,
        quoted_at: null, price_received_at: null, book_received_at: null,
      },
      day_bar: null,
      columns: ['trade_date', 'local_time', 'open', 'high', 'low', 'close', 'volume', 'session', 'complete', 'ts'],
      bars: [['2026-09-28', '19:59', '270000', '270000', '269500', '270000', 94996, 'AFTER', true, 1790593140]],
      reload: false,
    };
    const msg = parseLiveMessage(raw);
    expect(msg.quote?.change_pct).toBe(-5.43);
    expect(msg.bars[0]).toMatchObject({ session: 'AFTER', ts: 1790593140, complete: true });
    // A minute the collector sent without a volume keeps it unknown (never 0).
    const noVolume = parseLiveMessage({ ...raw, bars: [['2026-09-28', '19:59', '270000', '270000', '269500', '270000', null, 'AFTER', false, 1790593140]] });
    expect(noVolume.bars[0].volume).toBeNull();
    expect(() => parseLiveMessage({ ...raw, bars: [['x']] })).toThrow();
    expect(() => parseLiveMessage({ ...raw, columns: ['trade_date'] })).toThrow();
    // An older server without the ladder: the top only, totals unknown (never 0).
    expect(msg.quote?.levels).toEqual([]);
    expect(msg.quote?.total_bid_size).toBeNull();
    // The KR ladder as sent: a blank side stays null, the totals as stated.
    const ladder = parseLiveMessage({
      ...raw,
      quote: {
        ...raw.quote,
        levels: [
          { bid: '269500', bid_size: 1, ask: '270000', ask_size: 2 },
          { bid: null, bid_size: null, ask: '270500', ask_size: 40 },
        ],
        total_bid_size: 31000,
        total_ask_size: 0,
      },
    });
    expect(ladder.quote?.levels[1]).toEqual({ bid: null, bid_size: null, ask: '270500', ask_size: 40 });
    expect([ladder.quote?.total_bid_size, ladder.quote?.total_ask_size]).toEqual([31000, 0]);
    expect(() => parseLiveMessage({ ...raw, quote: { ...raw.quote, levels: 'x' } })).toThrow();
  });

  it('merges pushed minutes by start: the forming minute is replaced by the finished one', () => {
    const held = mergeLiveBars([], [bar(1120, '1', 'REGULAR', false)]);
    const next = mergeLiveBars(held, [bar(1120, '2'), bar(1180, '3', 'REGULAR', false)]);
    expect(next.map((b) => [b.ts, b.close, b.complete])).toEqual([
      [1120, '2', true],
      [1180, '3', false],
    ]);
  });

  it('appends live minutes after the server bars and replaces only cache rows', () => {
    const data = chart();
    const live = message();
    const view = withLive(data, live, [bar(1000, '999'), bar(1060, '150'), bar(1120, '102', 'AFTER', false)], true);
    // 09:00 is the lake's (kept), 09:01 was the cache's (replaced), 09:02 appended and forming.
    expect(view.bars.map((b) => b.close)).toEqual(['100', '150', '102']);
    expect(view.sessions).toEqual(['REGULAR', 'REGULAR', 'AFTER']);
    expect(view.times).toEqual([1000, 1060, 1120]);
    expect(view.formingLast).toBe(true);
    expect(view.appended).toBe(1);
    // Extended sessions off: the after-market minute stays out.
    expect(withLive(data, live, [bar(1120, '102', 'AFTER')], false).bars).toHaveLength(2);
    // A minute before the server's last is not inserted (overlays are aligned by index).
    expect(withLive(data, live, [bar(500, '1')], true).bars).toHaveLength(2);
    // Another instrument's message changes nothing.
    expect(withLive(data, message({ symbol: '000660' }), [bar(1120, '1')], true).bars).toHaveLength(2);
  });

  it('draws the forming daily bar the server summed from the day minutes, and builds none itself', () => {
    const committed = { date: '2026-09-28', open: '1', high: '1', low: '1', close: '1', volume: 1, turnover: null, quality: 'HEALTHY' };
    const formingBar = { date: '2026-09-29', open: '110000', high: '111000', low: '109500', close: '110050', volume: 150, turnover: '16534500', quality: 'HEALTHY' };
    const daily = chart({
      tf: 'D1',
      basis: 'COMPLETED_DAILY_BAR',
      bars: [committed, formingBar],
      sessions: null,
      row_ts: [1790553600, 1790640000],
      row_sources: ['LAKE', 'LAKE_REST'],
      forming_last: true,
      forming_daily: { state: 'APPENDED', reason: null, text: '진행 중 일봉 2026-09-29', trade_date: '2026-09-29', minutes: 5, first_minute: '09:00', last_minute: '15:30' },
    });
    // The server's candle as it gave it, marked forming (hollow, '형성 중'), with or without a live message.
    for (const live of [null, message({ day_bar: { trade_date: '2026-09-29', open: '2', high: '3', low: '1', close: '2', volume: null } })]) {
      const view = withLive(daily, live, [bar(1790640060, '9')], true);
      expect(view.bars).toEqual([committed, formingBar]);
      expect(view.formingLast).toBe(true);
      expect(view.appended).toBe(0);
    }
    // No forming bar from the server (a basis cut, no minute): the provider's day values make none.
    const cut = chart({ ...daily, bars: [committed], row_ts: [1790553600], row_sources: ['LAKE'], forming_last: false });
    const view = withLive(cut, message({ day_bar: { trade_date: '2026-09-29', open: '2', high: '3', low: '1', close: '2', volume: 9 } }), [], true);
    expect(view.bars).toEqual([committed]);
    expect(view.formingLast).toBe(false);
    // Weekly and monthly bars are the server's too.
    expect(withLive(chart({ ...daily, tf: 'W1' }), message(), [bar(1790640060, '9')], true).bars).toHaveLength(2);
  });

  it('moves the forming daily bar with regular-session ticks of its trade date, never makes one', () => {
    const committed = { date: '2026-09-28', open: '1', high: '1', low: '1', close: '1', volume: 1, turnover: null, quality: 'HEALTHY' };
    const formingBar = { date: '2026-09-29', open: '110000', high: '111000', low: '109500', close: '110050', volume: 150, turnover: '16534500', quality: 'HEALTHY' };
    const daily = chart({
      tf: 'D1', basis: 'COMPLETED_DAILY_BAR', bars: [committed, formingBar], sessions: null,
      row_ts: [1790553600, 1790640000], row_sources: ['LAKE', 'LAKE_REST'], forming_last: true,
      forming_daily: { state: 'APPENDED', reason: null, text: '진행 중 일봉 2026-09-29', trade_date: '2026-09-29', minutes: 5, first_minute: '09:00', last_minute: '15:30' },
    });
    const tick = (price: string, session: 'REGULAR' | 'AFTER' = 'REGULAR', day = '2026-09-29') =>
      message({
        quote: { session, venue: 'J', source: 'KIS_WS', price, prev_close: null, change: null, change_pct: null, day_open: null, day_high: null, day_low: null, day_volume: null, bid: null, ask: null, bid_size: null, ask_size: null, levels: [], total_bid_size: null, total_ask_size: null } as never,
        day_bar: { trade_date: day, open: '1', high: '1', low: '1', close: '1', volume: null },
      });
    // A new high: close and high move; open and volume stay the server's.
    const up = withLive(daily, tick('111500'), [], true).bars.at(-1);
    expect(up).toEqual({ ...formingBar, close: '111500', high: '111500' });
    // Inside the range: the close only.
    expect(withLive(daily, tick('110000'), [], true).bars.at(-1)).toEqual({ ...formingBar, close: '110000' });
    // A new low.
    expect(withLive(daily, tick('109000'), [], true).bars.at(-1)).toEqual({ ...formingBar, close: '109000', low: '109000' });
    // An after-hours tick, another trade date, or no forming bar from the server: unchanged.
    expect(withLive(daily, tick('120000', 'AFTER'), [], true).bars).toEqual([committed, formingBar]);
    expect(withLive(daily, tick('120000', 'REGULAR', '2026-09-30'), [], true).bars).toEqual([committed, formingBar]);
    const settled = chart({ ...daily, forming_last: false });
    expect(withLive(settled, tick('120000'), [], true).bars).toEqual([committed, formingBar]);
  });

  it('keeps the volume basis the server stated per row and states none for an appended minute', () => {
    const data = chart({ row_volume_basis: ['KRX_ONLY', 'KRX_ONLY'], volume_bases: [{ code: 'KRX_ONLY', text: 'KRX 체결만(넥스트레이드 제외)' }] });
    // 09:01 (a cache row) is replaced by its newer value and keeps the server's basis; 09:02 is appended — no basis until the server says.
    const view = withLive(data, message(), [bar(1060, '150'), bar(1120, '102', 'AFTER', false)], true);
    expect(view.bases).toEqual(['KRX_ONLY', 'KRX_ONLY', null]);
    expect(view.bases).toHaveLength(view.bars.length);
    // An older server without per-row bases: none are made up.
    expect(withLive(chart(), message(), [bar(1120, '1')], true).bases).toBeNull();
    // A forming minute without a volume keeps it unknown.
    const unknown: LiveBar = { ...bar(1120, '1', 'REGULAR', false), volume: null };
    expect(withLive(data, message(), [unknown], true).bars.at(-1)?.volume).toBeNull();
  });

  it('shades runs of extended sessions only', () => {
    expect(extendedRuns(['PRE', 'PRE', 'REGULAR', null, 'AFTER', 'AFTER', 'DAY'])).toEqual([
      { from: 0, to: 1, session: 'PRE' },
      { from: 4, to: 5, session: 'AFTER' },
      { from: 6, to: 6, session: 'DAY' },
    ]);
  });

  it('maps a US listing to the TradingView symbol and builds the widget address', () => {
    expect(tvSymbol('AAPL', 'NAS')).toBe('NASDAQ:AAPL');
    expect(tvSymbol('KO', 'NYS')).toBe('NYSE:KO');
    expect(tvSymbol('XYZ', null)).toBe('XYZ');
    const url = tvWidgetUrl('NASDAQ:AAPL', '1');
    expect(url.startsWith('https://www.tradingview-widget.com/embed-widget/advanced-chart/?locale=kr#')).toBe(true);
    expect(JSON.parse(decodeURIComponent(url.split('#')[1])).symbol).toBe('NASDAQ:AAPL');
  });
});

