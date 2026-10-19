/**
 * 증권사(HTS · MTS) 모양 캔들과 거래량 막대 — Lightweight Charts 사용자 시리즈(같은 라이브러리, 그리는 법만 바꿈, 정민님 10-19
 * "봉이 뚱뚱하고 뭉툭함 — 증권사 차트처럼"). 라이브러리 기본 캔들은 몸통 폭이 봉 칸의 약 80 %(설정 불가)라 봉 사이가 붙어 보인다.
 * 여기서는 장치 픽셀(device pixel) 격자에서 직접 칠한다:
 * - 몸통 = 봉 칸의 65 % 이하(반올림 뒤 홀짝 맞춤), 꼬리와 같은 홀짝(꼬리가 몸통 한가운데), 봉 사이 빈칸은 늘 1 장치 픽셀 이상(칸이 넓으면 2);
 * - 꼬리 = 1 CSS 픽셀(장치 픽셀 정수 배) — 확대해도 굵어지지 않는다;
 * - 확대·축소하면 몸통이 칸을 따라 바뀌고, 칸이 아주 좁으면 꼬리 한 줄만;
 * - 모든 좌표를 장치 픽셀로 반올림해 번지지 않는다(DPR 1 · 1.25 · 1.5 · 2).
 * 값은 서버 봉 그대로 — 색은 상승 빨강 · 하락 파랑(토큰), 형성 중인 봉은 속을 비운다.
 */
import { customSeriesDefaultOptions } from 'lightweight-charts';
import type {
  CustomData,
  CustomSeriesOptions,
  CustomSeriesPricePlotValues,
  CustomSeriesWhitespaceData,
  ICustomSeriesPaneRenderer,
  ICustomSeriesPaneView,
  PaneRendererCustomData,
  PriceToCoordinateConverter,
  Time,
} from 'lightweight-charts';

/** 캔들 한 봉 — `color` 는 라이브러리 규약대로 마지막 값 표지·가격선 색(상승·하락 색). */
export interface HtsCandle extends CustomData<Time> {
  open: number;
  high: number;
  low: number;
  close: number;
  /** 형성 중인 봉 — 테두리만, 속은 옅게. */
  hollow?: boolean;
}

/** 거래량 한 막대 — `color` = 막대 색. */
export interface HtsVolume extends CustomData<Time> {
  value: number;
}

export interface HtsCandleOptions extends CustomSeriesOptions {
  upColor: string;
  downColor: string;
  /** 형성 중인 봉의 속(상승 · 하락). */
  upHollowFill: string;
  downHollowFill: string;
}

/** 몸통이 봉 칸에서 차지하는 몫(증권사 차트의 가는 봉). */
export const BODY_SHARE = 0.65;

/**
 * 봉 칸 `barSpacing`(CSS 픽셀)과 장치 픽셀 비 `hpr` 에서의 몸통 · 꼬리 폭(장치 픽셀). 몸통은 꼬리와 홀짝이 같아 꼬리가 가운데에 오고,
 * 봉 사이 빈칸은 1 장치 픽셀 이상(칸이 6 장치 픽셀 이상이면 2 이상). 칸이 꼬리보다 좁으면 몸통 = 꼬리(한 줄).
 */
export function candleWidths(barSpacing: number, hpr: number): { body: number; wick: number } {
  const ratio = Number.isFinite(hpr) && hpr > 0 ? hpr : 1;
  const slot = Math.max(0, barSpacing) * ratio;
  const wick = Math.max(1, Math.floor(ratio));
  const gap = slot >= 6 ? 2 : 1;
  const room = Math.floor(slot) - gap;
  let body = Math.min(Math.round(slot * BODY_SHARE), room);
  if ((body - wick) % 2 !== 0) body -= 1;
  if (body < wick) body = wick;
  return { body, wick };
}

type Target = Parameters<ICustomSeriesPaneRenderer['draw']>[0];

const isCandle = (d: HtsCandle | CustomSeriesWhitespaceData<Time>): d is HtsCandle =>
  typeof (d as HtsCandle).close === 'number' && typeof (d as HtsCandle).open === 'number';

/** 캔들 시리즈 — `chart.addCustomSeries(new HtsCandleSeries(), { upColor, downColor, … })`. */
export class HtsCandleSeries implements ICustomSeriesPaneView<Time, HtsCandle, HtsCandleOptions> {
  private data: PaneRendererCustomData<Time, HtsCandle> | null = null;
  private options: HtsCandleOptions | null = null;

  renderer(): ICustomSeriesPaneRenderer {
    return { draw: (target: Target, toY: PriceToCoordinateConverter) => this.draw(target, toY) };
  }

  update(data: PaneRendererCustomData<Time, HtsCandle>, options: HtsCandleOptions): void {
    this.data = data;
    this.options = options;
  }

  priceValueBuilder(row: HtsCandle): CustomSeriesPricePlotValues {
    return [row.high, row.low, row.close];
  }

  isWhitespace(d: HtsCandle | CustomSeriesWhitespaceData<Time>): d is CustomSeriesWhitespaceData<Time> {
    return !isCandle(d);
  }

  defaultOptions(): HtsCandleOptions {
    return { ...customSeriesDefaultOptions, upColor: '#e5484d', downColor: '#3e63dd', upHollowFill: 'transparent', downHollowFill: 'transparent' };
  }

  destroy(): void {
    this.data = null;
    this.options = null;
  }

  private draw(target: Target, toY: PriceToCoordinateConverter): void {
    const data = this.data;
    const o = this.options;
    if (!data || !o || !data.visibleRange || !data.bars.length) return;
    target.useBitmapCoordinateSpace(({ context: ctx, horizontalPixelRatio: hpr, verticalPixelRatio: vpr }) => {
      const { body, wick } = candleWidths(data.barSpacing * (data.conflationFactor || 1), hpr);
      const minH = Math.max(1, Math.floor(vpr));
      const line = Math.max(1, Math.floor(hpr));
      const from = Math.max(0, data.visibleRange!.from);
      const to = Math.min(data.bars.length, data.visibleRange!.to);
      for (let i = from; i < to; i++) {
        const bar = data.bars[i];
        const d = bar.originalData;
        if (!isCandle(d)) continue;
        const yo = toY(d.open);
        const yc = toY(d.close);
        const yh = toY(d.high);
        const yl = toY(d.low);
        if (yo === null || yc === null || yh === null || yl === null) continue;
        const up = d.close >= d.open;
        const color = up ? o.upColor : o.downColor;
        const xc = Math.round(bar.x * hpr);
        const wx = xc - Math.floor(wick / 2);
        const bx = xc - Math.floor(body / 2);
        const hi = Math.round(yh * vpr);
        const lo = Math.round(yl * vpr);
        const top = Math.round(Math.min(yo, yc) * vpr);
        let bot = Math.round(Math.max(yo, yc) * vpr);
        if (bot - top < minH) {
          // 시가 = 종가(도지) — 몸통 한 줄.
          bot = top + minH;
        }
        ctx.fillStyle = color;
        if (!d.hollow || body <= wick + 2 * line) {
          ctx.fillRect(wx, hi, wick, Math.max(lo - hi, minH));
          ctx.fillRect(bx, top, body, bot - top);
          continue;
        }
        // 형성 중인 봉 — 꼬리는 몸통 밖만, 몸통은 테두리 + 옅은 속.
        if (top > hi) ctx.fillRect(wx, hi, wick, top - hi);
        if (lo > bot) ctx.fillRect(wx, bot, wick, lo - bot);
        ctx.fillStyle = up ? o.upHollowFill : o.downHollowFill;
        ctx.fillRect(bx, top, body, bot - top);
        ctx.fillStyle = color;
        ctx.fillRect(bx, top, body, line);
        ctx.fillRect(bx, bot - line, body, line);
        ctx.fillRect(bx, top, line, bot - top);
        ctx.fillRect(bx + body - line, top, line, bot - top);
      }
    });
  }
}

const isVolume = (d: HtsVolume | CustomSeriesWhitespaceData<Time>): d is HtsVolume => typeof (d as HtsVolume).value === 'number';

/** 거래량 막대 — 캔들 몸통과 같은 폭 규칙(봉과 막대가 한 줄로 선다). 막대 색 = 점의 `color`. */
export class HtsVolumeSeries implements ICustomSeriesPaneView<Time, HtsVolume, CustomSeriesOptions> {
  private data: PaneRendererCustomData<Time, HtsVolume> | null = null;

  renderer(): ICustomSeriesPaneRenderer {
    return { draw: (target: Target, toY: PriceToCoordinateConverter) => this.draw(target, toY) };
  }

  update(data: PaneRendererCustomData<Time, HtsVolume>): void {
    this.data = data;
  }

  priceValueBuilder(row: HtsVolume): CustomSeriesPricePlotValues {
    return [0, row.value];
  }

  isWhitespace(d: HtsVolume | CustomSeriesWhitespaceData<Time>): d is CustomSeriesWhitespaceData<Time> {
    return !isVolume(d);
  }

  defaultOptions(): CustomSeriesOptions {
    return { ...customSeriesDefaultOptions };
  }

  destroy(): void {
    this.data = null;
  }

  private draw(target: Target, toY: PriceToCoordinateConverter): void {
    const data = this.data;
    if (!data || !data.visibleRange || !data.bars.length) return;
    target.useBitmapCoordinateSpace(({ context: ctx, horizontalPixelRatio: hpr, verticalPixelRatio: vpr }) => {
      const { body } = candleWidths(data.barSpacing * (data.conflationFactor || 1), hpr);
      const zero = toY(0);
      if (zero === null) return;
      const base = Math.round(zero * vpr);
      const from = Math.max(0, data.visibleRange!.from);
      const to = Math.min(data.bars.length, data.visibleRange!.to);
      for (let i = from; i < to; i++) {
        const bar = data.bars[i];
        const d = bar.originalData;
        if (!isVolume(d) || d.value <= 0) continue;
        const y = toY(d.value);
        if (y === null) continue;
        const top = Math.min(Math.round(y * vpr), base - 1);
        ctx.fillStyle = d.color ?? bar.barColor;
        ctx.fillRect(Math.round(bar.x * hpr) - Math.floor(body / 2), top, body, base - top);
      }
    });
  }
}
