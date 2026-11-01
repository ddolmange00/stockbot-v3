/**
 * 서버 차트 봉 + 실시간 봉(수집기 캐시) → 그릴 봉(순수 함수). 값을 만들지 않는다:
 * - 1분봉: 서버 행 뒤에 실시간 분봉을 붙이고, 서버가 캐시에서 준 행(LIVE)은 더 새 실시간 값으로 바꾼다. lake 행(LAKE)은 그대로.
 *   서버 마지막 봉보다 앞에 새로 끼워야 하는 분은 넣지 않는다(겹침 값 배열이 봉 번호로 맞물려 있다 — 다음 서버 조회가 채운다).
 * - 5분봉·일·주·월봉: 붙이지 않는다(분을 묶는 것은 서버 일 — 진행 중 일봉도 서버가 그날 정규장 분봉으로 묶어 주고
 *   `forming_last` 로 밝힌다. 화면은 새 분이 오면 서버를 다시 묻는다 — ChartPanel).
 * - 일봉의 틱 갱신(정민님 2026-11-01 "토스처럼"): 서버가 준 진행 중 일봉이 있고 시세가 같은 거래일의 정규장 체결이면,
 *   그 봉의 종가를 체결가로 옮기고 고가·저가를 체결가까지 넓힌다. 시가·거래량은 서버 값 그대로(분봉 합이 정본),
 *   새 봉은 만들지 않는다 — 다음 분 서버 조회가 정본으로 되돌린다.
 * - 거래량을 공급자가 주지 않은 봉은 거래량 null 그대로(0 으로 바꾸지 않는다 — AGENTS §3).
 * - 거래량 기준은 서버가 행마다 밝힌 코드만 옮긴다. 서버 행에 없는 덧붙임 봉은 null(화면이 원천→기준을 다시 짓지 않는다 — 다음 서버 조회가 채운다).
 */
import { isIntradayTf, type Bar, type ChartData } from '../../data/instrument';
import type { LiveBar, LiveMessage } from '../../data/live';

export interface ChartView {
  bars: Bar[];
  sessions: (string | null)[] | null;
  times: number[] | null;
  /** 봉마다 서버가 밝힌 거래량 기준 코드(`ChartData.volume_bases` 의 code) — null = 서버가 밝히지 않은 봉. 일봉·옛 서버면 통째 null. */
  bases: (string | null)[] | null;
  formingLast: boolean;
  /** 서버 봉 뒤에 붙인 실시간 봉 수. */
  appended: number;
}

/** 일봉의 틱 갱신(모듈 주석): 진행 중 일봉 하나를 체결가로만 움직인다. */
function withTick(base: ChartView, bars: Bar[], forming: boolean, live: LiveMessage): ChartView {
  const last = bars.at(-1);
  const price = live.quote?.session === 'REGULAR' ? live.quote.price : null;
  if (!forming || !last || price === null || live.day_bar?.trade_date !== last.date) return base;
  const p = Number(price);
  if (!Number.isFinite(p) || p <= 0) return base;
  const moved: Bar = {
    ...last,
    close: price,
    high: p > Number(last.high) ? price : last.high,
    low: p < Number(last.low) ? price : last.low,
  };
  return { ...base, bars: [...bars.slice(0, -1), moved] };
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
  const serverBases = data.row_volume_basis && data.row_volume_basis.length === bars.length ? data.row_volume_basis : null;
  const base: ChartView = {
    bars: bars as Bar[],
    sessions: data.sessions,
    // 시간 축은 분봉만 — 일·주·월봉의 row_ts 는 쪽 넘기기 자리이고 축은 거래일이다.
    times: isIntradayTf(data.tf) ? data.row_ts : null,
    bases: serverBases,
    formingLast: data.forming_last,
    appended: 0,
  };
  const matches = live !== null && live.market === data.market && live.symbol === data.symbol;
  if (!matches) return base;

  if (data.tf === 'D1') return withTick(base, bars as Bar[], data.forming_last, live);
  if (data.tf !== 'M1' || !data.row_ts || data.row_ts.length !== bars.length || liveBars.length === 0) return base;
  const out = [...bars];
  const sessions = data.sessions && data.sessions.length === bars.length ? [...data.sessions] : bars.map(() => null);
  const times = [...data.row_ts];
  const bases: (string | null)[] | null = serverBases ? [...serverBases] : null;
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
      // 같은 분의 더 새 캐시 값 — 서버가 그 행에 밝힌 기준(같은 캐시·같은 분)은 그대로 둔다.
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
    bases?.push(null);
    forming = !b.complete;
    appended += 1;
  }
  return { bars: out, sessions, times, bases, formingLast: forming, appended };
}
