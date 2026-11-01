/**
 * 브리핑 › 오늘(시안 A '판독 먼저' — DESK-1101 §5-2) 그림 계산. 값은 전부 서버 것이고 여기서는 순서 · 이름표 · 좌표만 만든다:
 * - 지수 타일 8칸의 순서와 화면 이름(값 · 등락 · 작은 차트 점은 `ui.index_strip.v1` 그대로).
 * - 작은 차트 좌표 — 종가 점은 실선, 서버가 LIVE 로 표시한 지금 값은 점선 + 점(종가처럼 보이지 않게).
 * - 수급 누적 꺾은선 — 서버 투자자별 하루 순매수(`investor_market.boards[].rows`)를 날짜 순으로 이은 누적 좌표. 하루가 비면 그 뒤는
 *   잇지 않는다(빈 날을 0 으로 메우지 않음).
 */
import type { InvestorFlowRow } from '../../data/briefing';
import type { IndexItem, IndexSparkPoint } from '../../data/contracts';
import type { BriefMarket } from '../../router.svelte';

/** 지수 타일 — 시장 묶음 넷씩(고른 시장 묶음이 앞). */
export const TILE_KEYS: Readonly<Record<BriefMarket, readonly string[]>> = {
  KR: ['KOSPI', 'KOSDAQ', 'KR_NIGHT_FUTURES', 'USDKRW'],
  US: ['US_SPY', 'US_QQQ', 'US_DIA', 'VIX'],
};

export function tileKeys(market: BriefMarket): string[] {
  return market === 'KR' ? [...TILE_KEYS.KR, ...TILE_KEYS.US] : [...TILE_KEYS.US, ...TILE_KEYS.KR];
}

/** 타일 이름표 — 서버 이름의 한국어 말. 미 지수 칸은 ETF 값이라 ETF 이름을 붙인 채로 둔다(값과 이름이 어긋나지 않게). */
const TILE_NAME: Readonly<Record<string, string>> = {
  KOSPI: '코스피',
  KOSDAQ: '코스닥',
  KR_NIGHT_FUTURES: 'K200 야간선물',
  USDKRW: '원/달러',
  US_SPY: 'S&P 500 (SPY)',
  US_QQQ: '나스닥 100 (QQQ)',
  US_DIA: '다우 (DIA)',
  VIX: 'VIX',
};

export function tileName(item: Pick<IndexItem, 'key' | 'label'>): string {
  return Object.hasOwn(TILE_NAME, item.key) ? TILE_NAME[item.key] : item.label;
}

/** 서버 항목을 타일 순서로(없는 항목은 빠진다 — 계약 가드가 열 항목을 이미 보장). `hide` = 지금 빼는 항목(국장 주간 세션의
 *  야간선물 — `marketSession.ts` `NIGHT_ONLY_KEYS`). */
export function tilesOf(items: readonly IndexItem[], market: BriefMarket, hide: readonly string[] = []): IndexItem[] {
  const by = new Map(items.map((i) => [i.key, i]));
  return tileKeys(market).flatMap((k) => (by.has(k) && !hide.includes(k) ? [by.get(k)!] : []));
}

// ── 작은 차트 ──

export interface SparkGeom {
  /** 종가 점을 잇는 실선(`M … L …`). */
  line: string;
  /** 마지막 종가 → 지금 값(LIVE) 점선 — 지금 값이 없으면 null. */
  live: string | null;
  /** 끝 점(지금 값 또는 마지막 종가). */
  end: { x: number; y: number; live: boolean };
  /** 첫 점 대비 끝 점 — 선 색(상승 빨강 · 하락 파랑)만 정한다. */
  dir: 'up' | 'down' | 'flat';
  first: IndexSparkPoint;
  last: IndexSparkPoint;
  closes: number;
}

const r1 = (v: number) => Math.round(v * 10) / 10;

/** 점(오래된 것부터) → `w × h` 안의 좌표. 점이 둘 미만이면 null(선을 그릴 수 없음). 위아래 여백 `pad`. */
export function sparkGeom(points: readonly IndexSparkPoint[], w: number, h: number, pad = 3): SparkGeom | null {
  if (points.length < 2) return null;
  const values = points.map((p) => p.value);
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const span = hi - lo || 1;
  const x = (i: number) => r1((i / (points.length - 1)) * w);
  const y = (v: number) => r1(h - pad - ((v - lo) / span) * (h - pad * 2));
  const lastIsLive = points[points.length - 1].kind === 'LIVE';
  const closeCount = lastIsLive ? points.length - 1 : points.length;
  const line = points
    .slice(0, closeCount)
    .map((p, i) => `${i === 0 ? 'M' : 'L'}${x(i)} ${y(p.value)}`)
    .join(' ');
  const first = points[0];
  const last = points[points.length - 1];
  const endIdx = points.length - 1;
  const live = lastIsLive ? `M${x(endIdx - 1)} ${y(points[endIdx - 1].value)} L${x(endIdx)} ${y(last.value)}` : null;
  return {
    line,
    live,
    end: { x: x(endIdx), y: y(last.value), live: lastIsLive },
    dir: last.value > first.value ? 'up' : last.value < first.value ? 'down' : 'flat',
    first,
    last,
    closes: closeCount,
  };
}

/** 작은 차트의 낭독 · 툴팁 한 줄 — 무엇의 몇 점인지 · 끝 점이 지금 값인지 종가인지 · 원천. */
export function sparkCaption(item: Pick<IndexItem, 'key' | 'label' | 'spark'>): string | null {
  const s = item.spark;
  if (!s || s.points.length === 0) return null;
  const closes = s.points.filter((p) => p.kind === 'CLOSE');
  const md = (d: string) => `${d.slice(5, 7)}.${d.slice(8, 10)}`;
  const last = s.points[s.points.length - 1];
  const range = closes.length ? `${md(closes[0].date)}–${md(closes[closes.length - 1].date)} 세션 종가 ${closes.length}점` : '세션 종가 없음';
  const tail = last.kind === 'LIVE' ? ` · 끝 점선 = ${md(last.date)} 지금 값(장중)` : '';
  return `${tileName(item)} ${range}${tail} · ${s.source}`;
}

// ── 수급 누적 꺾은선 ──

export const FLOW_INVESTORS = [
  { key: 'foreign', label: '외국인', field: 'foreign_net_value' },
  { key: 'institution', label: '기관', field: 'institution_net_value' },
  { key: 'individual', label: '개인', field: 'individual_net_value' },
] as const;
export type FlowInvestor = (typeof FLOW_INVESTORS)[number]['key'];

export interface FlowLine {
  key: FlowInvestor;
  label: string;
  /** 날짜별 누적(서버 단위 그대로). 하루가 비면 그 날부터 null — 잇지 않는다. */
  values: (number | null)[];
}

export interface FlowLines {
  dates: string[];
  lines: FlowLine[];
}

/** 서버 하루 순매수 행(날짜 순) → 투자자별 누적. 날짜가 없는 행은 뺀다. */
export function flowLines(rows: readonly InvestorFlowRow[]): FlowLines {
  const dated = rows.filter((r): r is InvestorFlowRow & { date: string } => r.date !== null).sort((a, b) => a.date.localeCompare(b.date));
  return {
    dates: dated.map((r) => r.date),
    lines: FLOW_INVESTORS.map((g) => {
      let acc: number | null = 0;
      return {
        key: g.key,
        label: g.label,
        values: dated.map((r) => {
          const v = r[g.field];
          acc = acc === null || v === null ? null : acc + v;
          return acc;
        }),
      };
    }),
  };
}

export interface FlowGeom {
  paths: { key: FlowInvestor; d: string; end: { x: number; y: number; value: number } | null }[];
  /** 0 선 y. */
  zero: number;
  lo: number;
  hi: number;
  y: (v: number) => number;
}

/** 누적 꺾은선 좌표 — 0 을 늘 범위에 넣는다(위 = 순매수 누적, 아래 = 순매도 누적). 좌우 여백 `left` · `right`. */
export function flowGeom(f: FlowLines, w: number, h: number, left = 0, right = 0, pad = 6): FlowGeom | null {
  if (f.dates.length < 2) return null;
  const all = f.lines.flatMap((l) => l.values.filter((v): v is number => v !== null));
  if (all.length === 0) return null;
  const lo = Math.min(0, ...all);
  const hi = Math.max(0, ...all);
  const span = hi - lo || 1;
  const x = (i: number) => r1(left + (i / (f.dates.length - 1)) * (w - left - right));
  const y = (v: number) => r1(pad + (1 - (v - lo) / span) * (h - pad * 2));
  return {
    paths: f.lines.map((l) => {
      const parts: string[] = [];
      let pen = false;
      let end: { x: number; y: number; value: number } | null = null;
      for (let i = 0; i < l.values.length; i++) {
        const v = l.values[i];
        if (v === null) {
          pen = false;
          continue;
        }
        parts.push(`${pen ? 'L' : 'M'}${x(i)} ${y(v)}`);
        pen = true;
        end = { x: x(i), y: y(v), value: v };
      }
      return { key: l.key, d: parts.join(' '), end };
    }),
    zero: y(0),
    lo,
    hi,
    y,
  };
}
