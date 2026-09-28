/**
 * Lightweight Charts 위에 그리는 두 부품(시리즈 primitive) — 값은 만들지 않고 받은 것을 그 자리에 칠할 뿐이다.
 * - SessionBands: 장외 세션(프리·애프터·주간거래) 봉 구간의 배경 음영 + 구간 머리 글자.
 * - VolumeProfile: 서버 매물대(가격대별 거래량 비율)를 가격 축 옆에 가로 막대로.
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
