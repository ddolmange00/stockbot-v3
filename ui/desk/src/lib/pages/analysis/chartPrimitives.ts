/**
 * Lightweight Charts 위에 그리는 두 부품(시리즈 primitive) — 값은 만들지 않고 받은 것을 그 자리에 칠할 뿐이다.
 * - SessionBands: 장외 세션(프리·애프터·주간거래) 봉 구간의 배경 음영 + 구간 머리 글자.
 * - VolumeProfile: 서버 매물대(가격대별 거래량 비율)를 가격 축 옆에 가로 막대로.
 * - PatternLines: 서버 차트 패턴의 두 선 — 시작→형성 실선 + 사이 음영, 형성→끝 점선 연장, 끝에 이름표.
 * - SegmentLines: 두 점 선분(셋업의 진입·무효·하드 손절·위아래 선) — 서버 두 점 그대로, `extend` 면 같은 기울기로 오른쪽 끝까지, 끝에 이름표.
 */
import type {
  IChartApi,
  IPrimitivePaneRenderer,
  IPrimitivePaneView,
  ISeriesApi,
  ISeriesPrimitive,
  PrimitivePaneViewZOrder,
  SeriesAttachedParameter,
  SeriesType,
  Time,
} from 'lightweight-charts';

/** 연속한 같은 세션 봉 구간 [from, to](봉 번호, 양끝 포함). */
export interface SessionRun {
  from: number;
  to: number;
  session: string;
}

/** 세션 배열(봉마다 코드 또는 null) → 장외 세션 구간만. 순수 함수. */
export function extendedRuns(sessions: readonly (string | null)[]): SessionRun[] {
  const out: SessionRun[] = [];
  for (let i = 0; i < sessions.length; i++) {
    const s = sessions[i];
    if (!s || s === 'REGULAR') continue;
    const last = out.at(-1);
    if (last && last.session === s && last.to === i - 1) last.to = i;
    else out.push({ from: i, to: i, session: s });
  }
  return out;
}

type Target = Parameters<IPrimitivePaneRenderer['draw']>[0];

abstract class Primitive implements ISeriesPrimitive<Time> {
  protected chart: IChartApi | null = null;
  protected series: ISeriesApi<SeriesType, Time> | null = null;
  private request: (() => void) | null = null;
  private readonly view: IPrimitivePaneView;

  constructor(z: PrimitivePaneViewZOrder) {
    const renderer: IPrimitivePaneRenderer = {
      draw: () => {},
      drawBackground: (target: Target) => this.paint(target),
    };
    this.view = { zOrder: () => z, renderer: () => renderer };
  }

  attached(param: SeriesAttachedParameter<Time>): void {
    this.chart = param.chart as IChartApi;
    this.series = param.series as ISeriesApi<SeriesType, Time>;
    this.request = param.requestUpdate;
  }

  detached(): void {
    this.chart = null;
    this.series = null;
    this.request = null;
  }

  paneViews(): readonly IPrimitivePaneView[] {
    return [this.view];
  }

  protected update(): void {
    this.request?.();
  }

  protected abstract paint(target: Target): void;
}

export class SessionBands extends Primitive {
  private runs: SessionRun[] = [];
  private colors: Record<string, string> = {};
  private labels: Record<string, string> = {};
  private ink = '#7f7d78';
  private font = '10px monospace';

  constructor() {
    super('bottom');
  }

  set(runs: SessionRun[], colors: Record<string, string>, labels: Record<string, string>, ink: string, font: string): void {
    this.runs = runs;
    this.colors = colors;
    this.labels = labels;
    this.ink = ink;
    this.font = font;
    this.update();
  }

  protected paint(target: Target): void {
    const chart = this.chart;
    if (!chart || this.runs.length === 0) return;
    const ts = chart.timeScale();
    const half = ts.options().barSpacing / 2;
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      ctx.font = this.font;
      ctx.textBaseline = 'top';
      for (const run of this.runs) {
        const a = ts.logicalToCoordinate(run.from as never);
        const b = ts.logicalToCoordinate(run.to as never);
        if (a === null || b === null) continue;
        const x1 = Math.max(0, a - half);
        const x2 = Math.min(mediaSize.width, b + half);
        if (x2 <= 0 || x1 >= mediaSize.width || x2 <= x1) continue;
        ctx.fillStyle = this.colors[run.session] ?? 'rgba(127,125,120,0.08)';
        ctx.fillRect(x1, 0, x2 - x1, mediaSize.height);
        const text = this.labels[run.session];
        if (text && x2 - x1 > ctx.measureText(text).width + 8) {
          ctx.fillStyle = this.ink;
          ctx.fillText(text, x1 + 4, 4);
        }
      }
      ctx.restore();
    });
  }
}

/** 그릴 존 상자 — 봉 번호 구간·가격 구간·색(이미 진하기 반영)·이름표. */
export interface ZoneBoxPaint {
  from: number;
  to: number;
  open: boolean;
  lo: number;
  hi: number;
  fill: string;
  edge: string;
  dashed: boolean;
  label: string;
  ink: string;
}

/** 이름표 세로 배치 — 위에서부터 겹치지 않게 아래로 밀고, 칸을 벗어나면 뺀다(글자는 자르지 않는다). 순수 함수. */
export function stackLabels<T extends { y: number }>(items: readonly T[], gap: number, height: number): T[] {
  const sorted = [...items].sort((a, b) => a.y - b.y);
  const out: T[] = [];
  let floor = -Infinity;
  for (const item of sorted) {
    const y = Math.max(item.y, floor + gap);
    if (y < gap / 2 || y > height - gap / 2) continue;
    out.push({ ...item, y });
    floor = y;
  }
  return out;
}

/**
 * 지지·저항 존 — 생성 봉부터 현재(또는 이탈 봉)까지 가격 구간 사각형 + 위·아래 테두리 + 오른쪽 이름표.
 * 서버 존을 그 자리에 칠할 뿐이다(값·순위는 받은 그대로).
 */
export class ZoneBoxes extends Primitive {
  private boxes: ZoneBoxPaint[] = [];
  private font = '10px monospace';
  private labels = true;

  constructor() {
    super('bottom');
  }

  set(boxes: ZoneBoxPaint[], font: string, labels: boolean): void {
    this.boxes = boxes;
    this.font = font;
    this.labels = labels;
    this.update();
  }

  protected paint(target: Target): void {
    const chart = this.chart;
    const series = this.series;
    if (!chart || !series || this.boxes.length === 0) return;
    const ts = chart.timeScale();
    const half = ts.options().barSpacing / 2;
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      ctx.font = this.font;
      const names: { y: number; x: number; text: string; ink: string }[] = [];
      for (const b of this.boxes) {
        const top = series.priceToCoordinate(b.hi);
        const bottom = series.priceToCoordinate(b.lo);
        const a = ts.logicalToCoordinate(b.from as never);
        const e = ts.logicalToCoordinate(b.to as never);
        if (top === null || bottom === null || a === null || e === null) continue;
        const x1 = Math.max(0, a - half);
        const x2 = b.open ? mediaSize.width : Math.min(mediaSize.width, e + half);
        if (x2 <= 0 || x1 >= mediaSize.width || x2 <= x1) continue;
        const y1 = Math.min(top, bottom);
        const h = Math.max(1, Math.abs(bottom - top));
        if (y1 > mediaSize.height || y1 + h < 0) continue;
        ctx.fillStyle = b.fill;
        ctx.fillRect(x1, y1, x2 - x1, h);
        ctx.strokeStyle = b.edge;
        ctx.lineWidth = 1;
        ctx.setLineDash(b.dashed ? [3, 3] : []);
        ctx.beginPath();
        ctx.moveTo(x1, Math.round(y1) + 0.5);
        ctx.lineTo(x2, Math.round(y1) + 0.5);
        ctx.moveTo(x1, Math.round(y1 + h) - 0.5);
        ctx.lineTo(x2, Math.round(y1 + h) - 0.5);
        ctx.stroke();
        if (this.labels && b.label) names.push({ y: y1 + h / 2, x: x2, text: b.label, ink: b.ink });
      }
      ctx.setLineDash([]);
      ctx.textBaseline = 'middle';
      ctx.textAlign = 'right';
      for (const n of stackLabels(names, 12, mediaSize.height)) {
        ctx.fillStyle = n.ink;
        ctx.fillText(n.text, n.x - 4, n.y);
      }
      ctx.restore();
    });
  }
}

export interface ProfileBin {
  lo: number;
  hi: number;
  share: number;
}

export class VolumeProfile extends Primitive {
  private bins: ProfileBin[] = [];
  private poc: number | null = null;
  private fill = '#7f7d78';
  private strong = '#a8a6a1';

  constructor() {
    super('bottom');
  }

  set(bins: ProfileBin[], poc: number | null, fill: string, strong: string): void {
    this.bins = bins;
    this.poc = poc;
    this.fill = fill;
    this.strong = strong;
    this.update();
  }

  protected paint(target: Target): void {
    const series = this.series;
    if (!series || this.bins.length === 0) return;
    const maxShare = Math.max(...this.bins.map((b) => b.share), 1e-9);
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      const maxW = mediaSize.width * 0.24;
      ctx.save();
      this.bins.forEach((b, i) => {
        const top = series.priceToCoordinate(b.hi);
        const bottom = series.priceToCoordinate(b.lo);
        if (top === null || bottom === null) return;
        if (bottom < 0 || top > mediaSize.height) return;
        const w = (b.share / maxShare) * maxW;
        ctx.fillStyle = i === this.poc ? this.strong : this.fill;
        ctx.globalAlpha = i === this.poc ? 0.34 : 0.18;
        ctx.fillRect(mediaSize.width - w, top + 0.5, w, Math.max(1, bottom - top - 1));
      });
      ctx.restore();
    });
  }
}

/** 그릴 패턴 — 두 선의 [시작, 형성, 끝](봉 번호·선 값), 색, 이름표. */
export interface PatternPaint {
  upper: readonly { index: number; level: number }[];
  lower: readonly { index: number; level: number }[];
  fill: string;
  edge: string;
  label: string;
  ink: string;
}

export class PatternLines extends Primitive {
  private items: PatternPaint[] = [];
  private font = '10px monospace';
  private labels = true;

  constructor() {
    super('bottom');
  }

  set(items: PatternPaint[], font: string, labels: boolean): void {
    this.items = items;
    this.font = font;
    this.labels = labels;
    this.update();
  }

  protected paint(target: Target): void {
    const chart = this.chart;
    const series = this.series;
    if (!chart || !series || this.items.length === 0) return;
    const ts = chart.timeScale();
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      ctx.font = this.font;
      const names: { y: number; x: number; text: string; ink: string }[] = [];
      for (const p of this.items) {
        const xy = (pt: { index: number; level: number }) => {
          const x = ts.logicalToCoordinate(pt.index as never);
          const y = series.priceToCoordinate(pt.level);
          return x === null || y === null ? null : { x, y };
        };
        const up = p.upper.map(xy);
        const lo = p.lower.map(xy);
        if (up.some((v) => v === null) || lo.some((v) => v === null)) continue;
        const [u0, u1, u2] = up as { x: number; y: number }[];
        const [l0, l1, l2] = lo as { x: number; y: number }[];
        if (Math.max(u2.x, l2.x) < 0 || Math.min(u0.x, l0.x) > mediaSize.width) continue;
        // 형성 구간 — 두 선 사이 음영 + 실선.
        ctx.fillStyle = p.fill;
        ctx.beginPath();
        ctx.moveTo(u0.x, u0.y);
        ctx.lineTo(u1.x, u1.y);
        ctx.lineTo(l1.x, l1.y);
        ctx.lineTo(l0.x, l0.y);
        ctx.closePath();
        ctx.fill();
        ctx.strokeStyle = p.edge;
        ctx.lineWidth = 1;
        ctx.setLineDash([]);
        ctx.beginPath();
        ctx.moveTo(u0.x, u0.y);
        ctx.lineTo(u1.x, u1.y);
        ctx.moveTo(l0.x, l0.y);
        ctx.lineTo(l1.x, l1.y);
        ctx.stroke();
        // 형성 뒤 — 고정한 선의 연장(점선), 이탈·소멸·마지막 봉까지.
        if (u2.x > u1.x) {
          ctx.setLineDash([3, 3]);
          ctx.beginPath();
          ctx.moveTo(u1.x, u1.y);
          ctx.lineTo(u2.x, u2.y);
          ctx.moveTo(l1.x, l1.y);
          ctx.lineTo(l2.x, l2.y);
          ctx.stroke();
        }
        if (this.labels && p.label) names.push({ y: Math.min(u2.y, l2.y) - 8, x: u2.x, text: p.label, ink: p.ink });
      }
      ctx.setLineDash([]);
      ctx.textBaseline = 'middle';
      ctx.textAlign = 'right';
      for (const n of stackLabels(names, 12, mediaSize.height)) {
        ctx.fillStyle = n.ink;
        ctx.fillText(n.text, Math.min(n.x, mediaSize.width - 4), n.y);
      }
      ctx.restore();
    });
  }
}

/** 그릴 선분 — 두 점(봉 번호·값), 오른쪽 끝까지 이을지, 색·점선·굵기·이름표. */
export interface SegmentPaint {
  from: { index: number; level: number };
  to: { index: number; level: number };
  extend: boolean;
  color: string;
  dashed: boolean;
  /** 점선 무늬(px) — 주면 `dashed` 의 기본 무늬 대신. 셋업 X = [5, 4], H = [2, 3](정민님 10-19 시안). */
  dash?: number[];
  width: number;
  label: string | null;
  ink: string;
}

/** 점(셋업 피벗 동그라미) — 봉 번호 · 값, 속은 면 색, 테두리는 선 색. */
export interface DotPaint {
  index: number;
  level: number;
  radius: number;
  stroke: string;
  fill: string;
}

/** 두 점 선분 — 서버 점을 그 자리에 잇고, 연장은 같은 기울기(수평선이면 수평)로 칸 오른쪽 끝까지. */
export class SegmentLines extends Primitive {
  private items: SegmentPaint[] = [];
  private dots: DotPaint[] = [];
  private font = '10px monospace';
  private labels = true;

  constructor() {
    super('top');
  }

  set(items: SegmentPaint[], font: string, labels: boolean, dots: DotPaint[] = []): void {
    this.items = items;
    this.dots = dots;
    this.font = font;
    this.labels = labels;
    this.update();
  }

  protected paint(target: Target): void {
    const chart = this.chart;
    const series = this.series;
    if (!chart || !series || (this.items.length === 0 && this.dots.length === 0)) return;
    const ts = chart.timeScale();
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      ctx.font = this.font;
      const names: { y: number; x: number; text: string; ink: string }[] = [];
      for (const l of this.items) {
        const x1 = ts.logicalToCoordinate(l.from.index as never);
        const x2 = ts.logicalToCoordinate(l.to.index as never);
        const y1 = series.priceToCoordinate(l.from.level);
        const y2 = series.priceToCoordinate(l.to.level);
        if (x1 === null || x2 === null || y1 === null || y2 === null) continue;
        let ex: number = x2;
        let ey: number = y2;
        if (l.extend && mediaSize.width > x2) {
          const slope = x2 === x1 ? 0 : (y2 - y1) / (x2 - x1);
          ex = mediaSize.width;
          ey = y2 + slope * (ex - x2);
        }
        if (Math.max(x1, ex) < 0 || Math.min(x1, ex) > mediaSize.width) continue;
        ctx.strokeStyle = l.color;
        ctx.lineWidth = l.width;
        ctx.setLineDash(l.dash ?? (l.dashed ? [4, 3] : []));
        ctx.beginPath();
        ctx.moveTo(x1, y1);
        ctx.lineTo(ex, ey);
        ctx.stroke();
        if (this.labels && l.label) names.push({ y: ey - 7, x: Math.min(ex, mediaSize.width), text: l.label, ink: l.ink });
      }
      ctx.setLineDash([]);
      for (const d of this.dots) {
        const x = ts.logicalToCoordinate(d.index as never);
        const y = series.priceToCoordinate(d.level);
        if (x === null || y === null || x < -d.radius || x > mediaSize.width + d.radius) continue;
        ctx.beginPath();
        ctx.arc(x, y, d.radius, 0, Math.PI * 2);
        ctx.fillStyle = d.fill;
        ctx.fill();
        ctx.lineWidth = 1.5;
        ctx.strokeStyle = d.stroke;
        ctx.stroke();
      }
      ctx.textBaseline = 'middle';
      ctx.textAlign = 'right';
      for (const n of stackLabels(names, 12, mediaSize.height)) {
        ctx.fillStyle = n.ink;
        ctx.fillText(n.text, n.x - 4, n.y);
      }
      ctx.restore();
    });
  }
}
