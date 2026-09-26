/**
 * 캔버스 차트의 배치 계산(순수 함수) — 서버 봉(10진 문자열)을 그리기 좌표로 옮길 뿐이다. 값·지표·판정은 만들지 않는다:
 * 이동평균·패턴·지지/저항을 화면이 계산하지 않고, 겹치는 선은 서버가 준 레벨(러너 시나리오 진입·손절·목표 · 포지션 평단·손절)뿐이다.
 */
import type { Bar } from '../../data/instrument';

/** 그리기용 봉(수는 좌표 계산에만 — 글자는 서버 문자열 그대로). */
export interface PlotBar {
  bar: Bar;
  o: number;
  h: number;
  l: number;
  c: number;
  v: number;
}

export function plotBars(bars: readonly Bar[]): PlotBar[] {
  return bars.map((bar) => ({ bar, o: Number(bar.open), h: Number(bar.high), l: Number(bar.low), c: Number(bar.close), v: bar.volume }));
}

/** 서버 문자열의 소수 자릿수(축 글자를 서버와 같은 자릿수로 쓰려고). */
export function decimals(bars: readonly Bar[]): number {
  let most = 0;
  for (const b of bars) {
    for (const s of [b.open, b.high, b.low, b.close]) {
      const dot = s.indexOf('.');
      if (dot >= 0) most = Math.max(most, s.length - dot - 1);
    }
  }
  return Math.min(most, 4);
}

/** 보이는 구간 [from, to) — 길이 `span`(최소 `min`)을 `end` 에서 끝나게, 전체 안으로 자른다. */
export function clampWindow(total: number, end: number, span: number, min = 10): { from: number; to: number } {
  if (total <= 0) return { from: 0, to: 0 };
  const width = Math.max(Math.min(span, total), Math.min(min, total));
  const to = Math.min(Math.max(Math.round(end), width), total);
  return { from: to - width, to };
}

/** 가격 축 눈금(보기 좋은 간격 1·2·5×10^k). */
export function ticks(lo: number, hi: number, count = 5): number[] {
  if (!(hi > lo)) return [lo];
  const raw = (hi - lo) / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw;
  const out: number[] = [];
  for (let t = Math.ceil(lo / step) * step; t <= hi + step * 1e-9; t += step) out.push(t);
  return out;
}

/** 보이는 봉과 레벨의 가격 범위(위아래 여유 4%). 레벨은 보이는 봉 범위의 3배 밖이면 넣지 않는다(축이 눌려 봉이 사라지지 않게). */
export function priceRange(bars: readonly PlotBar[], levels: readonly number[]): { lo: number; hi: number } {
  if (bars.length === 0) return { lo: 0, hi: 1 };
  let lo = Math.min(...bars.map((b) => b.l));
  let hi = Math.max(...bars.map((b) => b.h));
  const span = hi - lo || Math.abs(hi) || 1;
  for (const p of levels) {
    if (p >= lo - span * 3 && p <= hi + span * 3) {
      lo = Math.min(lo, p);
      hi = Math.max(hi, p);
    }
  }
  const pad = (hi - lo || span) * 0.04;
  return { lo: lo - pad, hi: hi + pad };
}
