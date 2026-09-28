/**
 * 서버 차트 봉 + 실시간 봉(수집기 캐시) → 그릴 봉(순수 함수). 값을 만들지 않는다:
 * - 1분봉: 서버 행 뒤에 실시간 분봉을 붙이고, 서버가 캐시에서 준 행(LIVE)은 더 새 실시간 값으로 바꾼다. lake 행(LAKE)은 그대로.
 *   서버 마지막 봉보다 앞에 새로 끼워야 하는 분은 넣지 않는다(겹침 값 배열이 봉 번호로 맞물려 있다 — 다음 서버 조회가 채운다).
 * - 일봉: 정규장이 열려 있는 동안 서버가 준 "진행 중 일봉"(공급자의 당일 시가·고가·저가·현재가)을 마지막 봉으로.
 * - 5분봉: 붙이지 않는다(분을 묶는 것은 서버 일 — 화면은 서버를 다시 묻는다).
 */
import type { Bar, ChartData } from '../../data/instrument';
import type { LiveBar, LiveMessage } from '../../data/live';

export interface ChartView {
  bars: Bar[];
  sessions: (string | null)[] | null;
  times: number[] | null;
  formingLast: boolean;
  /** 진행 중 일봉의 거래량을 공급자가 주지 않았다(판독줄에 "—"). */
  formingVolumeUnknown: boolean;
  /** 서버 봉 뒤에 붙인 실시간 봉 수. */
  appended: number;
}

function liveBar(b: LiveBar, market: string): Bar {
  return {
    date: b.date,
    time: b.time,
    open: b.open,
    high: b.high,
    low: b.low,
    close: b.close,
    volume: b.volume,
    turnover: null,
    // 미장 분 거래량은 통합 체결이 아니다(서버 lake 분봉과 같은 이유로 DEGRADED).
    quality: market === 'US' ? 'DEGRADED' : 'HEALTHY',
  };
}

export function withLive(data: ChartData, live: LiveMessage | null, liveBars: readonly LiveBar[], ext: boolean): ChartView {
  const bars = data.bars ?? [];
  const base: ChartView = {
    bars: bars as Bar[],
    sessions: data.sessions,
    times: data.row_ts,
    formingLast: data.forming_last,
    formingVolumeUnknown: false,
    appended: 0,
  };
  const matches = live !== null && live.market === data.market && live.symbol === data.symbol;
  if (!matches) return base;

  if (data.tf === 'D1') {
    const day = live.day_bar;
    const last = bars.at(-1);
    if (!day || !last) return base;
    if (day.trade_date < last.date) return base;
    const forming: Bar = {
      date: day.trade_date,
      open: day.open,
      high: day.high,
      low: day.low,
      close: day.close,
      volume: day.volume ?? 0,
      turnover: null,
      quality: 'HEALTHY',
    };
    const out = day.trade_date === last.date ? [...bars.slice(0, -1), forming] : [...bars, forming];
    return { ...base, bars: out, formingLast: true, formingVolumeUnknown: day.volume === null, appended: out.length - bars.length };
  }

  if (data.tf !== 'M1' || !data.row_ts || data.row_ts.length !== bars.length || liveBars.length === 0) return base;
  const out = [...bars];
  const sessions = data.sessions && data.sessions.length === bars.length ? [...data.sessions] : bars.map(() => null);
  const times = [...data.row_ts];
  const sources = data.row_sources && data.row_sources.length === bars.length ? data.row_sources : null;
  const index = new Map<number, number>();
  times.forEach((t, i) => index.set(t, i));
  const lastTs = times.at(-1) ?? -Infinity;
  let forming = data.forming_last;
  let appended = 0;
  for (const b of liveBars) {
    if (!ext && b.session !== 'REGULAR') continue;
    const at = index.get(b.ts);
    if (at !== undefined) {
      if (sources && sources[at] !== 'LIVE') continue;
      out[at] = liveBar(b, data.market);
      sessions[at] = b.session;
      if (at === out.length - 1) forming = !b.complete;
      continue;
    }
    if (b.ts <= lastTs) continue;
    out.push(liveBar(b, data.market));
    sessions.push(b.session);
    times.push(b.ts);
    forming = !b.complete;
    appended += 1;
  }
  return { bars: out, sessions, times, formingLast: forming, formingVolumeUnknown: false, appended };
}
