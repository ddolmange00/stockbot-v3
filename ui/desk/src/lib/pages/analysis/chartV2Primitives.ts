/**
 * 종목분석 v2 차트의 그리기 부품(시리즈 primitive) — 값은 받은 그대로, 화면은 자리만 정한다.
 * - AxisPills: 가격축 위 값 글자(셋업 E/X/H · 봇 레벨 · 현재가 + 세션 남은 시간)와 그 왼쪽 이름 글자 — 상자 없이 그 선의 색 글자만
 *   (2026-10-25 정민님 "축에 상자 가격표 없이" · 시안 ChartPC), 겹치지 않게 민다(`relaxPills`). 그림 칸 쪽 이름은 바탕색 테두리로 봉 위에서도 읽힌다.
 * - Callouts: 차트 위 말풍선(패턴 이름 · 셋업 이름 · 로트 체결) — 봉과 다른 말풍선을 피해서(`placeCallouts`), 꼬리는 앵커를 가리킨다.
 * - Drawings: 사용자 그림(추세선 · 수평선 · 사각형 · 피보나치 · 글자) + 그리는 중인 미리보기.
 * 매 그리기마다 좌표를 다시 재므로(확대 · 이동 · 칸 크기) 화면과 늘 맞는다.
 */
import type { IChartApi, IPrimitivePaneRenderer, IPrimitivePaneView, ISeriesApi, ISeriesPrimitive, SeriesAttachedParameter, SeriesType, Time } from 'lightweight-charts';
import { FIB_RATIOS, placeCallouts, relaxPills, type CalloutWant, type Rect } from './chartV2';

type Target = Parameters<IPrimitivePaneRenderer['draw']>[0];
type Ctx = CanvasRenderingContext2D;

abstract class Base implements ISeriesPrimitive<Time> {
  protected chart: IChartApi | null = null;
  protected series: ISeriesApi<SeriesType, Time> | null = null;
  private request: (() => void) | null = null;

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

  protected update(): void {
    this.request?.();
  }
}

function view(draw: (t: Target) => void): IPrimitivePaneView {
  const renderer: IPrimitivePaneRenderer = { draw };
  return { zOrder: () => 'top', renderer: () => renderer };
}

function roundRect(ctx: Ctx, x: number, y: number, w: number, h: number, r: number) {
  const rr = Math.min(r, h / 2, w / 2);
  ctx.beginPath();
  ctx.moveTo(x + rr, y);
  ctx.arcTo(x + w, y, x + w, y + h, rr);
  ctx.arcTo(x + w, y + h, x, y + h, rr);
  ctx.arcTo(x, y + h, x, y, rr);
  ctx.arcTo(x, y, x + w, y, rr);
  ctx.closePath();
}

/** 이름 알약을 그리는 가장 좁은 가격 칸 폭(px). */
const NAME_MIN_WIDTH = 560;

/** 가격축 알약 하나 — 가격, 축 위 값 글자, 이름(없으면 이름 알약 없음), 색, 글자색, 둘째 줄(현재가의 남은 시간). */
export interface AxisPillItem {
  key: string;
  price: number;
  value: string;
  name: string | null;
  fill: string;
  ink: string;
  sub?: string | null;
  /** 현재가 — 맨 위 순위, 두 줄 높이. */
  main?: boolean;
}

/** 글자 테두리(바탕색) — 상자 대신 봉 · 선 위에서 글자를 읽히게. */
function haloText(ctx: Ctx, text: string, x: number, y: number, halo: string | null): void {
  if (halo) {
    ctx.save();
    ctx.lineWidth = 3;
    ctx.lineJoin = 'round';
    ctx.strokeStyle = halo;
    ctx.strokeText(text, x, y);
    ctx.restore();
  }
  ctx.fillText(text, x, y);
}

export class AxisPills extends Base {
  private items: AxisPillItem[] = [];
  private font = '12px monospace';
  private nameFont = '12px sans-serif';
  private halo: string | null = null;
  /** 마지막 그리기에서 정한 자리(가격 칸 · 가격축이 같은 자리를 쓴다). */
  private laid: (AxisPillItem & { top: number; h: number; y: number })[] = [];
  private readonly paneView = view((t) => this.paintNames(t));
  private readonly axisView = view((t) => this.paintAxis(t));

  set(items: AxisPillItem[], font: string, nameFont: string, halo: string | null = null): void {
    this.items = items;
    this.font = font;
    this.nameFont = nameFont;
    this.halo = halo;
    this.update();
  }

  updateAllViews(): void {
    const s = this.series;
    if (!s) return;
    const height = this.chart?.panes()[0]?.getHeight() ?? 0;
    const raw = this.items.flatMap((it) => {
      const y = s.priceToCoordinate(it.price);
      return y === null || y < -20 || y > height + 20 ? [] : [{ ...it, y, h: it.main && it.sub ? 30 : 15 }];
    });
    this.laid = relaxPills(raw, 1, Math.max(2, height - 1));
  }

  paneViews(): readonly IPrimitivePaneView[] {
    return [this.paneView];
  }

  priceAxisPaneViews(): readonly IPrimitivePaneView[] {
    return [this.axisView];
  }

  /** 가격축 — 값 글자만(그 선의 색), 상자 없음. 현재가는 둘째 줄에 남은 시간. */
  private paintAxis(target: Target): void {
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      ctx.textAlign = 'left';
      ctx.textBaseline = 'middle';
      ctx.font = this.font;
      for (const p of this.laid) {
        // 바탕색 면(테두리 · 색 없음)으로 그 자리의 눈금 숫자만 가린다 — 보이는 것은 선 색 글자뿐.
        if (this.halo) {
          ctx.fillStyle = this.halo;
          ctx.fillRect(0, p.top, mediaSize.width, p.h);
        }
        ctx.fillStyle = p.ink;
        if (p.main && p.sub) {
          haloText(ctx, p.value, 6, p.top + 8, this.halo);
          ctx.globalAlpha = 0.8;
          haloText(ctx, p.sub, 6, p.top + 22, this.halo);
          ctx.globalAlpha = 1;
        } else haloText(ctx, p.value, 6, p.top + p.h / 2 + 0.5, this.halo);
      }
      ctx.restore();
    });
  }

  /** 그림 칸 오른쪽 끝 — 이름 글자(그 선의 색, 바탕색 테두리). 좁은 칸(폰)은 이름 없이 값만. */
  private paintNames(target: Target): void {
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      if (mediaSize.width < NAME_MIN_WIDTH) return;
      ctx.save();
      ctx.font = this.nameFont;
      ctx.textBaseline = 'middle';
      ctx.textAlign = 'right';
      for (const p of this.laid) {
        if (!p.name) continue;
        ctx.fillStyle = p.ink;
        haloText(ctx, p.name, mediaSize.width - 6, p.top + p.h / 2 + 0.5, this.halo);
      }
      ctx.restore();
    });
  }

  /** 이름 알약이 차지한 자리(말풍선이 피한다) — 마지막 그리기 기준, 칸 폭이 필요하다. */
  nameRects(width: number, measure: (s: string) => number): Rect[] {
    if (width < NAME_MIN_WIDTH) return [];
    return this.laid.filter((p) => p.name).map((p) => {
      const w = Math.ceil(measure(p.name as string)) + 4;
      return { x: width - w - 6, y: p.top - 3, w: w + 8, h: p.h + 6 };
    });
  }
}

/** 말풍선 — 앵커(봉 번호 · 가격), 쪽, 글자, 색, 순위, 반대쪽 앵커 가격. */
export interface CalloutItem {
  key: string;
  index: number;
  price: number;
  /** 반대쪽(봉 반대 끝) 가격 — 위 말풍선이면 저가, 아래면 고가. */
  price2?: number;
  side: 'up' | 'down';
  text: string;
  fill: string;
  ink: string;
  /** 테두리(패턴 이름 = 면 색 바탕 + 가는 선). */
  edge?: string | null;
  priority: number;
  /** 꼬리 없이(패턴 · 셋업 이름 — 도형 위 이름표). */
  plain?: boolean;
}

export class Callouts extends Base {
  private items: CalloutItem[] = [];
  private highs: number[] = [];
  private lows: number[] = [];
  private font = '13px sans-serif';
  private lead = '#c6c6c1';
  private avoid: ((width: number, measure: (s: string) => number) => Rect[]) | null = null;
  private readonly paneView = view((t) => this.paint(t));

  set(items: CalloutItem[], highs: number[], lows: number[], font: string, lead: string, avoid: ((width: number, measure: (s: string) => number) => Rect[]) | null = null): void {
    this.items = items;
    this.highs = highs;
    this.lows = lows;
    this.font = font;
    this.lead = lead;
    this.avoid = avoid;
    this.update();
  }

  paneViews(): readonly IPrimitivePaneView[] {
    return [this.paneView];
  }

  private paint(target: Target): void {
    const chart = this.chart;
    const series = this.series;
    if (!chart || !series || this.items.length === 0) return;
    const ts = chart.timeScale();
    const spacing = ts.options().barSpacing;
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      ctx.font = this.font;
      const h = 22;
      const wants: (CalloutWant & { it: CalloutItem })[] = [];
      for (const it of this.items) {
        const ax = ts.logicalToCoordinate(it.index as never);
        const ay = series.priceToCoordinate(it.price);
        if (ax === null || ay === null || ax < -40 || ax > mediaSize.width + 40) continue;
        const ay2 = it.price2 !== undefined ? series.priceToCoordinate(it.price2) : null;
        wants.push({ key: it.key, ax, ay, ...(ay2 !== null ? { ay2 } : {}), w: Math.ceil(ctx.measureText(it.text).width) + 16, h, side: it.side, priority: it.priority, it });
      }
      if (!wants.length) {
        ctx.restore();
        return;
      }
      // 봉 상자(보이는 봉만) — 말풍선이 봉을 가리지 않게.
      const range = ts.getVisibleLogicalRange();
      const obstacles: Rect[] = [];
      if (range) {
        const from = Math.max(0, Math.floor(range.from));
        const to = Math.min(this.highs.length - 1, Math.ceil(range.to));
        const half = Math.max(1, spacing * 0.35);
        for (let i = from; i <= to; i++) {
          const x = ts.logicalToCoordinate(i as never);
          const yh = series.priceToCoordinate(this.highs[i]);
          const yl = series.priceToCoordinate(this.lows[i]);
          if (x === null || yh === null || yl === null) continue;
          obstacles.push({ x: x - half - 1, y: yh - 2, w: half * 2 + 2, h: yl - yh + 4 });
        }
      }
      const first = this.avoid ? this.avoid(mediaSize.width, (s) => ctx.measureText(s).width) : [];
      const placed = placeCallouts(wants, obstacles, { w: mediaSize.width, h: mediaSize.height }, first);
      const byKey = new Map(wants.map((w) => [w.key, w.it]));
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      for (const p of placed) {
        const it = byKey.get(p.key);
        if (!it) continue;
        const px = Math.max(p.x + 7, Math.min(p.x + p.w - 7, p.ax));
        if (it.plain) {
          // 도형 이름표가 도형에서 멀리 밀려났으면 점선으로 잇는다.
          const ey = p.side === 'up' ? p.y + p.h : p.y;
          if (Math.abs(ey - p.ay) > 28) {
            ctx.strokeStyle = this.lead;
            ctx.lineWidth = 1;
            ctx.setLineDash([2, 3]);
            ctx.beginPath();
            ctx.moveTo(px, ey);
            ctx.lineTo(p.ax, p.ay);
            ctx.stroke();
            ctx.setLineDash([]);
          }
        } else {
          // 꼬리 + 멀면 점선 이음.
          const tipY = p.side === 'up' ? p.y + p.h + 4 : p.y - 4;
          const baseY = p.side === 'up' ? p.y + p.h : p.y;
          const gapToAnchor = p.side === 'up' ? p.ay - tipY : tipY - p.ay;
          if (gapToAnchor > 6) {
            ctx.strokeStyle = this.lead;
            ctx.lineWidth = 1;
            ctx.setLineDash([2, 2]);
            ctx.beginPath();
            ctx.moveTo(px, tipY);
            ctx.lineTo(p.ax, p.side === 'up' ? p.ay - 2 : p.ay + 2);
            ctx.stroke();
            ctx.setLineDash([]);
          }
          ctx.fillStyle = it.fill;
          ctx.beginPath();
          ctx.moveTo(px - 4, baseY);
          ctx.lineTo(px + 4, baseY);
          ctx.lineTo(px, tipY);
          ctx.closePath();
          ctx.fill();
        }
        ctx.fillStyle = it.fill;
        roundRect(ctx, p.x, p.y, p.w, p.h, 6);
        ctx.fill();
        if (it.edge) {
          ctx.strokeStyle = it.edge;
          ctx.lineWidth = 1;
          ctx.stroke();
        }
        ctx.fillStyle = it.ink;
        ctx.fillText(it.text, p.x + p.w / 2, p.y + p.h / 2 + 0.5);
      }
      ctx.restore();
    });
  }
}

/** 화면 좌표의 그림 — 부모가 봉 번호 · 가격으로 넘긴다(점 = 봉 번호 + 가격). */
export interface DrawingPaint {
  id: string;
  kind: 'trend' | 'hline' | 'rect' | 'fib' | 'text';
  pts: { index: number; price: number }[];
  text?: string;
  /** 그리는 중(미리보기) — 흐리게. */
  preview?: boolean;
}

export class Drawings extends Base {
  private items: DrawingPaint[] = [];
  private ink = '#161615';
  private accent = '#c96442';
  private font = '13px sans-serif';
  private mono = '11px monospace';
  private fmt: (p: number) => string = (p) => String(p);
  private readonly paneView = view((t) => this.paint(t));

  set(items: DrawingPaint[], ink: string, accent: string, font: string, mono: string, fmt: (p: number) => string): void {
    this.items = items;
    this.ink = ink;
    this.accent = accent;
    this.font = font;
    this.mono = mono;
    this.fmt = fmt;
    this.update();
  }

  paneViews(): readonly IPrimitivePaneView[] {
    return [this.paneView];
  }

  private paint(target: Target): void {
    const chart = this.chart;
    const series = this.series;
    if (!chart || !series || this.items.length === 0) return;
    const ts = chart.timeScale();
    target.useMediaCoordinateSpace(({ context: ctx, mediaSize }) => {
      ctx.save();
      for (const d of this.items) {
        const xy = d.pts.map((p) => ({ x: ts.logicalToCoordinate(p.index as never), y: series.priceToCoordinate(p.price), price: p.price }));
        if (xy.some((p) => p.x === null || p.y === null)) continue;
        const pts = xy as { x: number; y: number; price: number }[];
        ctx.globalAlpha = d.preview ? 0.6 : 1;
        ctx.strokeStyle = this.accent;
        ctx.fillStyle = this.accent;
        ctx.lineWidth = 1.5;
        ctx.setLineDash([]);
        if (d.kind === 'trend' && pts.length === 2) {
          ctx.beginPath();
          ctx.moveTo(pts[0].x, pts[0].y);
          ctx.lineTo(pts[1].x, pts[1].y);
          ctx.stroke();
          for (const p of pts) {
            ctx.beginPath();
            ctx.arc(p.x, p.y, 3, 0, Math.PI * 2);
            ctx.fill();
          }
        } else if (d.kind === 'hline' && pts.length === 1) {
          ctx.beginPath();
          ctx.moveTo(0, Math.round(pts[0].y) + 0.5);
          ctx.lineTo(mediaSize.width, Math.round(pts[0].y) + 0.5);
          ctx.stroke();
          ctx.font = this.mono;
          ctx.textBaseline = 'bottom';
          ctx.textAlign = 'left';
          ctx.fillText(this.fmt(pts[0].price), 6, pts[0].y - 3);
        } else if (d.kind === 'rect' && pts.length === 2) {
          const x = Math.min(pts[0].x, pts[1].x);
          const y = Math.min(pts[0].y, pts[1].y);
          const w = Math.abs(pts[1].x - pts[0].x);
          const h = Math.abs(pts[1].y - pts[0].y);
          ctx.globalAlpha = d.preview ? 0.08 : 0.12;
          ctx.fillRect(x, y, w, h);
          ctx.globalAlpha = d.preview ? 0.6 : 1;
          ctx.strokeRect(x + 0.5, y + 0.5, w, h);
        } else if (d.kind === 'fib' && pts.length === 2) {
          const [a, b] = pts;
          const x1 = Math.min(a.x, b.x);
          const x2 = Math.max(a.x, b.x, x1 + 40);
          ctx.font = this.mono;
          ctx.textBaseline = 'bottom';
          ctx.textAlign = 'left';
          for (const r of FIB_RATIOS) {
            const price = b.price + (a.price - b.price) * r;
            const y = series.priceToCoordinate(price);
            if (y === null) continue;
            ctx.globalAlpha = d.preview ? 0.5 : r === 0 || r === 1 ? 1 : 0.75;
            ctx.beginPath();
            ctx.moveTo(x1, Math.round(y) + 0.5);
            ctx.lineTo(x2, Math.round(y) + 0.5);
            ctx.stroke();
            ctx.fillText(`${r.toFixed(3)} · ${this.fmt(price)}`, x1 + 4, y - 2);
          }
          ctx.globalAlpha = 0.35;
          ctx.setLineDash([3, 3]);
          ctx.beginPath();
          ctx.moveTo(a.x, a.y);
          ctx.lineTo(b.x, b.y);
          ctx.stroke();
        } else if (d.kind === 'text' && pts.length === 1 && d.text) {
          ctx.font = this.font;
          ctx.textBaseline = 'middle';
          ctx.textAlign = 'left';
          ctx.fillStyle = this.ink;
          ctx.fillText(d.text, pts[0].x + 4, pts[0].y);
          ctx.fillStyle = this.accent;
          ctx.beginPath();
          ctx.arc(pts[0].x, pts[0].y, 2.5, 0, Math.PI * 2);
          ctx.fill();
        }
      }
      ctx.restore();
    });
  }
}
