/**
 * 차트 지난 쪽 잇기(순수 함수, 분봉·일·주·월봉) — 서버가 쪽마다 준 봉·행별 값을 시간 순서로 이어 붙일 뿐이다. 값·지표·기준을 만들지 않는다:
 * - 쪽은 서버 `before` 커서로 받는다(받은 가장 오래된 봉의 `row_ts` — 그보다 앞선 봉들). 겹친 봉(같은 `row_ts`)은 새 쪽 것을 둔다.
 *   일·주·월봉의 쪽은 서버가 한 가격 기준 뷰(전 구간, 마지막 봉 기준)에서 잘라 준 것이다 — 이어 붙이면 한 번에 받은 것과 같다.
 * - 행마다 붙은 값(봉 · 세션 · 시각 · 원천 · 거래량 기준 · 주·월봉의 묶인 세션 수·마지막 거래일 · 이동평균 · 볼린저 · RSI · MACD · 전봉 대비 · 세션 VWAP · 앵커가 같은 앵커드 VWAP · CVD 봉)은
 *   그 쪽 서버 값을 그대로 앞에 붙인다.
 *   존·매물대·스윙·구조·패턴처럼 "지금" 한 벌인 겹침은 첫 쪽(가장 새 쪽) 것만 쓴다.
 * - 두 쪽의 가격 기준(서버 `price_basis.code` · `factor_revision`)이 다르면 잇지 않는다(null) — 그사이 계수가 알려진 것이라 지난 쪽을 다시 받는다.
 */
import type { ChartCut, ChartData, ChartOverlays } from '../../data/instrument';

/** 행별 값 배열을 고치는 함수 — 값의 모양(수 · CVD 봉)과 상관없이 행 순서만 다룬다. */
type RowPick = <T>(values: readonly T[], key: string) => (T | null)[];

/** 행별 겹침 값 배열을 `pick` 으로 고친 겹침(행 수가 맞지 않으면 그 배열은 null 로 채운다). */
function mapRows(o: ChartOverlays, pick: RowPick): ChartOverlays {
  return {
    ...o,
    ma: o.ma.map((m) => ({ ...m, values: pick(m.values, `ma:${m.window}`) })),
    ema: o.ema.map((m) => ({ ...m, values: pick(m.values, `ema:${m.window}`) })),
    bollinger: o.bollinger && { ...o.bollinger, lower: pick(o.bollinger.lower, 'bb:lower'), mid: pick(o.bollinger.mid, 'bb:mid'), upper: pick(o.bollinger.upper, 'bb:upper') },
    rsi: o.rsi && { ...o.rsi, values: pick(o.rsi.values, 'rsi') },
    macd: o.macd && { ...o.macd, macd: pick(o.macd.macd, 'macd:macd'), signal_line: pick(o.macd.signal_line, 'macd:signal'), histogram: pick(o.macd.histogram, 'macd:hist') },
    change_pct: pick(o.change_pct, 'change'),
    // 세션 VWAP · 띠(세션마다 그 세션 봉만 읽음 — 같은 봉이면 쪽이 달라도 같은 값).
    vwap: o.vwap && {
      ...o.vwap,
      session: o.vwap.session && {
        values: pick(o.vwap.session.values, 'vwap:values'),
        upper_1: pick(o.vwap.session.upper_1, 'vwap:upper_1'),
        lower_1: pick(o.vwap.session.lower_1, 'vwap:lower_1'),
        upper_2: pick(o.vwap.session.upper_2, 'vwap:upper_2'),
        lower_2: pick(o.vwap.session.lower_2, 'vwap:lower_2'),
      },
    },
    // 앵커드 VWAP — 앵커(종류 · 앵커 봉 시작)가 같은 줄끼리만 잇는다(앵커부터의 합이라 쪽이 달라도 같은 봉은 같은 값).
    // 지난 쪽에 같은 앵커가 없으면 그 쪽 봉은 비운다.
    avwap: o.avwap.map((a) => ({ ...a, series: a.series && pick(a.series, `avwap:${a.anchor_kind}:${a.anchor_ts ?? ''}`) })),
    // CVD 봉(누적은 서버가 달력 기간마다 앞 봉부터 셈 — 같은 봉이면 쪽이 달라도 같은 값).
    cvd: o.cvd && { ...o.cvd, bars: pick(o.cvd.bars, 'cvd') },
  };
}

/** 키 → 행별 값 배열(이어 붙일 쪽에서 같은 이름의 배열을 찾는다). */
function rowSeries(o: ChartOverlays | null): Map<string, readonly unknown[]> {
  const out = new Map<string, readonly unknown[]>();
  if (!o) return out;
  mapRows(o, (values, key) => {
    out.set(key, values);
    return [...values];
  });
  return out;
}

const nulls = (n: number): null[] => Array.from({ length: n }, () => null);

/** 행 배열을 `keep` 의 행만 남긴다(길이가 봉과 다르면 null). */
function keepRows<T>(values: readonly T[] | null, n: number, keep: readonly number[]): T[] | null {
  return values && values.length === n ? keep.map((i) => values[i]) : null;
}

/** `data` 의 봉 중 `ts` 보다 앞서 시작한 것만(지난 쪽을 첫 쪽 앞에 다시 붙일 때 — 첫 쪽이 앞으로 밀려도 빈틈이 없다). */
export function sliceOlder(data: ChartData, ts: number): ChartData {
  const bars = data.bars ?? [];
  const stamps = data.row_ts;
  if (!stamps || stamps.length !== bars.length) return { ...data, bars: [], row_ts: [], bar_count: 0 };
  const keep = stamps.flatMap((t, i) => (t < ts ? [i] : []));
  if (keep.length === bars.length) return data;
  const n = bars.length;
  return {
    ...data,
    bars: keep.map((i) => bars[i]),
    row_ts: keep.map((i) => stamps[i]),
    sessions: keepRows(data.sessions, n, keep),
    row_sources: keepRows(data.row_sources, n, keep),
    row_volume_basis: keepRows(data.row_volume_basis, n, keep),
    bar_sessions: keepRows(data.bar_sessions, n, keep),
    bar_last_trade_date: keepRows(data.bar_last_trade_date, n, keep),
    overlays: data.overlays && mapRows(data.overlays, <T,>(values: readonly T[]) => keepRows(values, n, keep) ?? nulls(keep.length)),
    cuts: data.cuts && data.cuts.filter((c) => c.row_ts === null || c.row_ts < ts),
    break_marks: data.break_marks && data.break_marks.filter((m) => m.row_ts === null || m.row_ts < ts),
    bar_count: keep.length,
  };
}

function cutKey(c: ChartCut): string {
  return `${c.row_ts ?? c.trade_date}|${c.reason}`;
}

/**
 * 지난 쪽 `older` 를 `newer` 앞에 잇는다 — `newer` 의 첫 봉보다 앞선 봉만, 같은 시각은 `newer` 것.
 * 넘기기 상태(`has_older` · `older_cursor`)는 `older` 의 것(더 오래된 쪽이 다음 커서를 안다). 가격 기준이 다르면 null.
 */
export function appendOlder(newer: ChartData, older: ChartData): ChartData | null {
  if ((newer.price_basis?.code ?? null) !== (older.price_basis?.code ?? null) || newer.factor_revision !== older.factor_revision) return null;
  const head = newer.bars ?? [];
  const first = newer.row_ts?.[0];
  const prior = first === undefined ? older : sliceOlder(older, first);
  const add = prior.bars ?? [];
  const paging = { has_older: older.has_older, older_cursor: older.older_cursor };
  if (!head.length) return { ...prior, ...paging };
  if (!add.length) return { ...newer, ...paging };
  const n = add.length;
  const m = head.length;
  const join = <T>(a: readonly T[] | null, b: readonly T[] | null): T[] | null =>
    a && b && a.length === n && b.length === m ? [...a, ...b] : null;
  const priorRows = rowSeries(prior.overlays);
  const overlays =
    newer.overlays &&
    mapRows(newer.overlays, <T,>(values: readonly T[], key: string) => {
      const before = priorRows.get(key);
      return [...(before?.length === n ? (before as readonly T[]) : nulls(n)), ...values];
    });
  const seen = new Set<string>();
  const cuts =
    newer.cuts === null && prior.cuts === null
      ? null
      : [...(prior.cuts ?? []), ...(newer.cuts ?? [])].filter((c) => {
          const key = cutKey(c);
          if (seen.has(key)) return false;
          seen.add(key);
          return true;
        });
  const marked = new Set<string>();
  const breakMarks =
    newer.break_marks === null && prior.break_marks === null
      ? null
      : [...(prior.break_marks ?? []), ...(newer.break_marks ?? [])].filter((m) => {
          const key = `${m.row_ts ?? m.trade_date}|${m.status}`;
          if (marked.has(key)) return false;
          marked.add(key);
          return true;
        });
  const actions = new Map(newer.applied_actions.map((a) => [`${a.kind}|${a.ex_date}|${a.price_factor}`, a]));
  for (const a of prior.applied_actions) actions.set(`${a.kind}|${a.ex_date}|${a.price_factor}`, a);
  return {
    ...newer,
    ...paging,
    bars: [...add, ...head],
    row_ts: join(prior.row_ts, newer.row_ts),
    sessions: join(prior.sessions, newer.sessions),
    row_sources: join(prior.row_sources, newer.row_sources),
    row_volume_basis: join(prior.row_volume_basis, newer.row_volume_basis),
    bar_sessions: join(prior.bar_sessions, newer.bar_sessions),
    bar_last_trade_date: join(prior.bar_last_trade_date, newer.bar_last_trade_date),
    overlays,
    cuts,
    break_marks: breakMarks,
    applied_actions: [...actions.values()],
    bar_count: n + m,
    months_read: [...new Set([...prior.months_read, ...newer.months_read])],
    unread: [...new Set([...prior.unread, ...newer.unread])],
  };
}
