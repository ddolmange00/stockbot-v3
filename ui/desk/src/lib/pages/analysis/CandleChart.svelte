<script lang="ts" module>
  /** 겹쳐 그리는 수평선 — 서버가 준 가격(10진 문자열)과 그 출처 이름. `key` 는 카드 강조에 쓰는 식별자. */
  export interface Level {
    key: string;
    price: string;
    label: string;
    tone: 'entry' | 'stop' | 'target' | 'avg';
  }

  /** 봉 위 핀(공시 등) — 날짜(거래일)로 붙는다. */
  export interface Mark {
    id: string;
    date: string;
    label: string;
  }

  /** 겹침 토글 — 켠 것만 그린다(값은 서버 `overlays`). */
  export interface OverlayShow {
    ma?: boolean;
    bollinger?: boolean;
    profile?: boolean;
    swings?: boolean;
    range?: boolean;
  }

  /** 이동평균 창별 선 색(범례와 같은 값). */
  export const MA_COLORS: Readonly<Record<number, string>> = { 5: '#b69cff', 20: '#e2c66d', 60: '#2ad4c4', 120: '#d98be0' };
</script>

<script lang="ts">
  /**
   * 캔들 차트(캔버스) — 서버 봉을 그대로 그린다(§5.4 A1 · 차트 탭 · P-01 미니 · 후보 미니).
   * 한국 관례 색(상승 빨강 · 하락 파랑), 마지막 종가 점선 + 축 태그, 서버 레벨 선 + 오른쪽 이름표, 거래량 막대, 공시 핀.
   * 겹침(이동평균 · 볼린저 · 매물대 · 스윙 지지/저항 · 52주 고저)은 서버 `overlays` 값만 그린다 — 화면이 지표를 계산하지 않는다.
   * 상호작용(interactive): 드래그 이동 · 휠 확대 · 더블클릭 복귀 · 봉 위 = 십자선 + 그 봉의 시고저종·거래량·등락률 떠 있는 칸
   * (터치 = 탭) · 레벨 위 = `onlevel`.
   */
  import { onMount } from 'svelte';
  import type { Bar, ChartOverlays } from '../../data/instrument';
  import { clampWindow, decimals, plotBars, priceRange, ticks } from './chart';
  import { priceText } from './view';

  let {
    bars,
    levels = [],
    marks = [],
    height = 360,
    interactive = true,
    initialSpan = 120,
    label,
    overlays = null,
    show = {},
    onlevel,
    onmark,
  }: {
    bars: readonly Bar[];
    levels?: readonly Level[];
    marks?: readonly Mark[];
    height?: number;
    interactive?: boolean;
    initialSpan?: number;
    label: string;
    overlays?: ChartOverlays | null;
    show?: OverlayShow;
    onlevel?: (key: string | null) => void;
    onmark?: (id: string) => void;
  } = $props();

  const AXIS_W = 72;
  const DATE_H = 18;

  let host: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let width = $state(0);
  const plot = $derived(plotBars(bars));
  // 축 글자 자릿수 — 서버 자릿수를 넘지 않고, 1 이상 가격은 둘째 자리까지(미장 4자리 원값은 판독줄·툴팁).
  const digits = $derived(Math.min(decimals(bars), Math.abs(Number(bars.at(-1)?.close ?? 0)) >= 1 ? 2 : 4));
  const fmt = $derived(new Intl.NumberFormat('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits }));
  let end = $state(Number.POSITIVE_INFINITY);
  let span = $state(120);
  let hover = $state<number | null>(null);
  let pointerY = $state<number | null>(null);
  let pointerX = $state(0);
  let hoverLevel: string | null = null;

  $effect(() => {
    // 봉이 바뀌면(다른 종목·시간틀) 처음 보기로.
    void bars;
    end = Number.POSITIVE_INFINITY;
    span = initialSpan;
    hover = null;
  });

  const view = $derived(clampWindow(plot.length, Number.isFinite(end) ? end : plot.length, span));
  const visible = $derived(plot.slice(view.from, view.to));
  const extraLevels = $derived.by(() => {
    const out: number[] = [];
    if (overlays && show.swings && overlays.swings) {
      for (const p of [overlays.swings.support, overlays.swings.resistance]) if (p !== null) out.push(Number(p));
    }
    if (overlays && show.range && overlays.range_52w) {
      for (const p of [overlays.range_52w.high, overlays.range_52w.low]) if (p !== null) out.push(Number(p));
    }
    if (overlays && show.bollinger && overlays.bollinger) {
      for (let i = view.from; i < view.to; i++) {
        const u = overlays.bollinger.upper[i];
        const l = overlays.bollinger.lower[i];
        if (u !== null && u !== undefined) out.push(u);
        if (l !== null && l !== undefined) out.push(l);
      }
    }
    return out.filter((n) => Number.isFinite(n));
  });
  const levelPrices = $derived([...levels.map((l) => Number(l.price)).filter((n) => Number.isFinite(n)), ...extraLevels]);
  const range = $derived(priceRange(visible, levelPrices));
  const volH = $derived(interactive ? Math.round(height * 0.16) : Math.round(height * 0.18));
  const priceH = $derived(height - volH - DATE_H);
  const plotW = $derived(Math.max(0, width - AXIS_W));
  const step = $derived(visible.length ? plotW / visible.length : 0);

  function y(price: number): number {
    return 4 + (1 - (price - range.lo) / (range.hi - range.lo || 1)) * (priceH - 8);
  }

  function priceAt(py: number): number {
    return range.lo + (1 - (py - 4) / (priceH - 8)) * (range.hi - range.lo);
  }

  function colors() {
    const s = getComputedStyle(host);
    const v = (name: string, fallback: string) => s.getPropertyValue(name).trim() || fallback;
    return {
      up: v('--up', '#ff5468'),
      down: v('--down', '#4a8dff'),
      ink: v('--ink', '#ecebe7'),
      ink2: v('--ink2', '#a8a6a1'),
      ink3: v('--ink3', '#7f7d78'),
      line: v('--line', '#232325'),
      line2: v('--line2', '#313134'),
      bg: v('--bg', '#0b0b0c'),
      accent: v('--accent', '#b69cff'),
      ok: v('--ok', '#34d1a4'),
      warn: v('--warn', '#f5a524'),
      crit: v('--crit', '#ff7a45'),
      mono: v('--f-mono', 'monospace'),
    };
  }

  function toneColor(c: ReturnType<typeof colors>, tone: Level['tone']): string {
    return tone === 'entry' ? c.accent : tone === 'stop' ? c.warn : tone === 'target' ? c.ok : c.ink2;
  }

  /** 봉 이름표 — 일봉 "YYYY-MM-DD", 분봉 "MM.DD HH:MM". */
  function barLabel(b: Bar): string {
    return b.time ? `${b.date.slice(5, 7)}.${b.date.slice(8, 10)} ${b.time}` : b.date;
  }

  function hline(ctx: CanvasRenderingContext2D, price: number, color: string, dash: number[], text: string | null, align: 'left' | 'right' = 'right') {
    if (!Number.isFinite(price) || price < range.lo || price > range.hi) return;
    const ly = Math.round(y(price)) + 0.5;
    ctx.save();
    ctx.setLineDash(dash);
    ctx.strokeStyle = color;
    ctx.beginPath();
    ctx.moveTo(0, ly);
    ctx.lineTo(plotW, ly);
    ctx.stroke();
    if (text) {
      const tx = align === 'right' ? plotW - 4 : 4;
      const w = ctx.measureText(text).width;
      ctx.fillStyle = getComputedStyle(host).getPropertyValue('--bg').trim() || '#0b0b0c';
      ctx.globalAlpha = 0.78;
      ctx.fillRect(align === 'right' ? tx - w - 3 : tx - 3, ly - 15, w + 6, 14);
      ctx.globalAlpha = 1;
      ctx.fillStyle = color;
      ctx.textAlign = align;
      ctx.fillText(text, tx, ly - 8);
    }
    ctx.restore();
  }

  function series(ctx: CanvasRenderingContext2D, values: readonly (number | null)[], color: string, widthPx = 1.25) {
    ctx.save();
    ctx.strokeStyle = color;
    ctx.lineWidth = widthPx;
    ctx.beginPath();
    let open = false;
    for (let i = view.from; i < view.to; i++) {
      const v = values[i];
      if (v === null || v === undefined || !Number.isFinite(v)) {
        open = false;
        continue;
      }
      const x = (i - view.from) * step + step / 2;
      const py = y(v);
      if (open) ctx.lineTo(x, py);
      else ctx.moveTo(x, py);
      open = true;
    }
    ctx.stroke();
    ctx.restore();
  }

  function draw() {
    if (!canvas || width <= 0) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    const c = colors();
    ctx.font = `11px ${c.mono}`;
    ctx.textBaseline = 'middle';
    // 격자 + 가격 축
    for (const t of ticks(range.lo, range.hi, interactive ? 5 : 3)) {
      const ty = Math.round(y(t)) + 0.5;
      ctx.strokeStyle = c.line;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(0, ty);
      ctx.lineTo(plotW, ty);
      ctx.stroke();
      ctx.fillStyle = c.ink3;
      ctx.textAlign = 'left';
      ctx.fillText(fmt.format(t), plotW + 6, ty);
    }
    // 매물대(가격대별 거래량) — 봉 뒤에 오른쪽에서 왼쪽으로
    const vp = overlays?.volume_profile;
    if (show.profile && vp?.bins?.length) {
      const maxShare = Math.max(...vp.bins.map((b) => b.share), 1e-9);
      const maxW = plotW * 0.24;
      vp.bins.forEach((b, i) => {
        const top = y(b.hi);
        const bottom = y(b.lo);
        if (bottom < 0 || top > priceH) return;
        const w = (b.share / maxShare) * maxW;
        ctx.fillStyle = i === vp.poc_index ? c.ink2 : c.ink3;
        ctx.globalAlpha = i === vp.poc_index ? 0.34 : 0.18;
        ctx.fillRect(plotW - w, top + 0.5, w, Math.max(1, bottom - top - 1));
      });
      ctx.globalAlpha = 1;
    }
    // 볼린저
    const bb = overlays?.bollinger;
    if (show.bollinger && bb) {
      ctx.save();
      ctx.setLineDash([2, 3]);
      series(ctx, bb.upper, c.ink3, 1);
      series(ctx, bb.lower, c.ink3, 1);
      ctx.restore();
      series(ctx, bb.mid, c.line2, 1);
    }
    // 거래량
    const vMax = Math.max(1, ...visible.map((b) => b.v));
    const body = Math.max(1, Math.min(12, step * 0.7));
    visible.forEach((b, i) => {
      const x = i * step + step / 2;
      const upBar = b.c >= b.o;
      ctx.fillStyle = upBar ? c.up : c.down;
      ctx.globalAlpha = 0.35;
      const vh = (b.v / vMax) * (volH - 4);
      ctx.fillRect(x - body / 2, priceH + DATE_H + volH - vh, body, vh);
      ctx.globalAlpha = 1;
      // 캔들
      ctx.strokeStyle = upBar ? c.up : c.down;
      ctx.beginPath();
      ctx.moveTo(Math.round(x) + 0.5, y(b.h));
      ctx.lineTo(Math.round(x) + 0.5, y(b.l));
      ctx.stroke();
      const top = y(Math.max(b.o, b.c));
      const bh = Math.max(1, y(Math.min(b.o, b.c)) - top);
      ctx.fillRect(x - body / 2, top, body, bh);
    });
    // 이동평균
    if (show.ma && overlays) {
      for (const m of overlays.ma) series(ctx, m.values, MA_COLORS[m.window] ?? c.ink2);
    }
    // 날짜 축
    ctx.fillStyle = c.ink3;
    const dateY = priceH + DATE_H / 2;
    if (visible.length) {
      const n = interactive ? Math.max(2, Math.min(6, Math.floor(plotW / 110))) : 2;
      const picks = [...new Set(Array.from({ length: n }, (_, k) => Math.round((k * (visible.length - 1)) / (n - 1))))];
      picks.forEach((i, k) => {
        ctx.textAlign = k === 0 ? 'left' : k === picks.length - 1 ? 'right' : 'center';
        ctx.fillText(barLabel(visible[i].bar), Math.min(Math.max(i * step + step / 2, 0), plotW), dateY);
      });
    }
    // 공시 핀
    const index = new Map(visible.map((b, i) => [b.bar.date, i]));
    for (const m of marks) {
      const i = index.get(m.date);
      if (i === undefined) continue;
      const x = i * step + step / 2;
      const py = y(visible[i].h) - 8;
      ctx.fillStyle = c.accent;
      ctx.beginPath();
      ctx.moveTo(x, py + 5);
      ctx.lineTo(x - 4, py - 2);
      ctx.lineTo(x + 4, py - 2);
      ctx.closePath();
      ctx.fill();
    }
    // 스윙 고저 점 + 가장 가까운 지지·저항
    const sw = overlays?.swings;
    if (show.swings && sw) {
      // 서버 봉 이름표 = 일봉 "YYYY-MM-DD" · 분봉 "YYYY-MM-DD HH:MM".
      const dates = new Map(visible.map((b, i) => [b.bar.time ? `${b.bar.date} ${b.bar.time}` : b.bar.date, i]));
      for (const p of sw.pivots ?? []) {
        const i = p.date === null ? undefined : dates.get(p.date);
        if (i === undefined) continue;
        const x = i * step + step / 2;
        const price = Number(p.price);
        ctx.fillStyle = c.ink2;
        ctx.beginPath();
        if (p.kind === 'HIGH') {
          const py = y(price) - 6;
          ctx.moveTo(x, py + 4);
          ctx.lineTo(x - 3.5, py - 2);
          ctx.lineTo(x + 3.5, py - 2);
        } else {
          const py = y(price) + 6;
          ctx.moveTo(x, py - 4);
          ctx.lineTo(x - 3.5, py + 2);
          ctx.lineTo(x + 3.5, py + 2);
        }
        ctx.closePath();
        ctx.fill();
      }
      if (sw.support !== null) hline(ctx, Number(sw.support), c.ok, [6, 3], `지지 ${priceText(sw.support)}`, 'left');
      if (sw.resistance !== null) hline(ctx, Number(sw.resistance), c.crit, [6, 3], `저항 ${priceText(sw.resistance)}`, 'left');
    }
    // 52주 고저
    const r52 = overlays?.range_52w;
    if (show.range && r52) {
      if (r52.high !== null) hline(ctx, Number(r52.high), c.ink2, [1, 3], `52주 고 ${priceText(r52.high)}`, 'left');
      if (r52.low !== null) hline(ctx, Number(r52.low), c.ink2, [1, 3], `52주 저 ${priceText(r52.low)}`, 'left');
    }
    // 서버 레벨
    for (const l of levels) hline(ctx, Number(l.price), toneColor(c, l.tone), [4, 3], l.label);
    // 마지막 종가 점선 + 축 태그
    const last = visible.at(-1);
    if (last) {
      const ly = Math.round(y(last.c)) + 0.5;
      ctx.setLineDash([4, 3]);
      ctx.strokeStyle = c.ink2;
      ctx.beginPath();
      ctx.moveTo(0, ly);
      ctx.lineTo(plotW, ly);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = c.ink;
      ctx.fillRect(plotW + 2, ly - 8, AXIS_W - 4, 16);
      ctx.fillStyle = c.bg;
      ctx.textAlign = 'left';
      ctx.fillText(priceText(last.bar.close), plotW + 6, ly);
    }
    ctx.setLineDash([]);
    // 십자선(봉 세로선 + 포인터 가격 가로선과 축 태그)
    if (interactive && hover !== null && hover >= 0 && hover < visible.length) {
      const x = Math.round(hover * step + step / 2) + 0.5;
      ctx.strokeStyle = c.ink3;
      ctx.setLineDash([3, 3]);
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, priceH + DATE_H + volH);
      ctx.stroke();
      if (pointerY !== null && pointerY >= 0 && pointerY <= priceH) {
        const py = Math.round(pointerY) + 0.5;
        ctx.beginPath();
        ctx.moveTo(0, py);
        ctx.lineTo(plotW, py);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = c.ink2;
        ctx.fillRect(plotW + 2, py - 8, AXIS_W - 4, 16);
        ctx.fillStyle = c.bg;
        ctx.textAlign = 'left';
        ctx.fillText(fmt.format(priceAt(pointerY)), plotW + 6, py);
      }
      ctx.setLineDash([]);
    }
  }

  $effect(() => {
    // 그림에 쓰는 값이 바뀔 때마다 한 번 그린다.
    void [visible, levels, marks, width, height, hover, pointerY, range, overlays, show.ma, show.bollinger, show.profile, show.swings, show.range];
    draw();
  });

  onMount(() => {
    const ro = new ResizeObserver((entries) => {
      width = Math.floor(entries[0].contentRect.width);
    });
    ro.observe(host);
    // 휠 확대는 페이지 스크롤을 막아야 해서 수동(passive 아님)으로 건다.
    canvas.addEventListener('wheel', onwheel, { passive: false });
    return () => {
      ro.disconnect();
      canvas.removeEventListener('wheel', onwheel);
    };
  });

  // ── 상호작용 ──
  let drag: { x: number; end: number; moved: boolean; touch: boolean } | null = null;

  function indexAt(clientX: number): number | null {
    const r = canvas.getBoundingClientRect();
    const x = clientX - r.left;
    if (x < 0 || x > plotW || step <= 0) return null;
    return Math.min(visible.length - 1, Math.floor(x / step));
  }

  function point(e: PointerEvent) {
    const r = canvas.getBoundingClientRect();
    pointerX = e.clientX - r.left;
    pointerY = e.clientY - r.top;
    hover = indexAt(e.clientX);
  }

  function onpointerdown(e: PointerEvent) {
    if (!interactive) return;
    drag = { x: e.clientX, end: view.to, moved: false, touch: e.pointerType !== 'mouse' };
    canvas.setPointerCapture(e.pointerId);
  }

  function onpointermove(e: PointerEvent) {
    if (!interactive) return;
    if (drag && step > 0) {
      const shift = Math.round((drag.x - e.clientX) / step);
      if (shift !== 0) drag.moved = true;
      if (drag.moved) {
        end = drag.end + shift;
        if (drag.touch) return;
      }
    }
    if (e.pointerType === 'mouse') point(e);
    if (onlevel && e.pointerType === 'mouse') {
      const r = canvas.getBoundingClientRect();
      const py = e.clientY - r.top;
      const near = levels.find((l) => Math.abs(y(Number(l.price)) - py) <= 4)?.key ?? null;
      if (near !== hoverLevel) {
        hoverLevel = near;
        onlevel(near);
      }
    }
  }

  function onpointerup(e: PointerEvent) {
    const wasDrag = drag?.moved ?? false;
    const touch = drag?.touch ?? false;
    drag = null;
    if (wasDrag) return;
    // 터치 = 탭한 봉의 값을 띄운다(다시 탭 = 다른 봉, 바깥 = 닫기).
    if (touch) point(e);
    if (!onmark) return;
    const i = indexAt(e.clientX);
    if (i === null) return;
    const hit = marks.find((m) => m.date === visible[i]?.bar.date);
    if (hit) onmark(hit.id);
  }

  function onwheel(e: WheelEvent) {
    if (!interactive) return;
    e.preventDefault();
    span = Math.max(10, Math.min(plot.length, Math.round(span * (e.deltaY > 0 ? 1.15 : 0.87))));
    end = view.to;
  }

  function reset() {
    end = Number.POSITIVE_INFINITY;
    span = initialSpan;
  }

  const hoveredIndex = $derived(hover !== null && visible[hover] ? view.from + hover : null);
  const lastIndex = $derived(plot.length ? plot.length - 1 : null);
  const shownIndex = $derived(hoveredIndex ?? lastIndex);
  const shown = $derived(shownIndex !== null ? (plot[shownIndex]?.bar ?? null) : null);
  const change = $derived(shownIndex !== null && overlays?.change_pct.length === plot.length ? (overlays.change_pct[shownIndex] ?? null) : null);
  const vol = new Intl.NumberFormat('en-US');

  function pctText(v: number | null): string {
    if (v === null) return '—';
    return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
  }

  const tipLeft = $derived(pointerX > plotW / 2);
</script>

<div class="chart" bind:this={host}>
  {#if interactive}
    <p class="readout tnum" aria-live="off">
      {#if shown}
        <span class="d">{barLabel(shown)}{hoveredIndex === null ? ' · 마지막 봉' : ''}</span>
        <span>시 {priceText(shown.open)}</span><span>고 {priceText(shown.high)}</span><span>저 {priceText(shown.low)}</span><span>종 {priceText(shown.close)}</span>
        {#if overlays}<span class:up={(change ?? 0) > 0} class:down={(change ?? 0) < 0}>{pctText(change)}</span>{/if}
        <span>거래량 {vol.format(shown.volume)}</span>
        {#if shown.quality !== 'HEALTHY'}<span class="q">품질 이상</span>{/if}
      {/if}
    </p>
  {/if}
  <div class="plot" role="img" aria-label={label}>
    <canvas
      bind:this={canvas}
      style:height="{height}px"
      aria-hidden="true"
      {onpointerdown}
      {onpointermove}
      {onpointerup}
      onpointerleave={(e) => {
        if (e.pointerType !== 'mouse') return;
        hover = null;
        pointerY = null;
        if (hoverLevel !== null) {
          hoverLevel = null;
          onlevel?.(null);
        }
      }}
      ondblclick={reset}
      class:interactive
    ></canvas>
    {#if interactive && hoveredIndex !== null && shown}
      <div class="float tnum" class:left={tipLeft} style:--x="{pointerX}px" aria-hidden="true">
        <b>{barLabel(shown)}</b>
        <span>시가 {priceText(shown.open)}</span>
        <span>고가 {priceText(shown.high)}</span>
        <span>저가 {priceText(shown.low)}</span>
        <span>종가 {priceText(shown.close)}{#if overlays} <i class:up={(change ?? 0) > 0} class:down={(change ?? 0) < 0}>{pctText(change)}</i>{/if}</span>
        <span>거래량 {vol.format(shown.volume)}</span>
      </div>
    {/if}
  </div>
</div>

<style>
  .chart {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  .plot {
    position: relative;
  }

  canvas {
    display: block;
    width: 100%;
    touch-action: pan-y;
  }

  canvas.interactive {
    cursor: crosshair;
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    min-height: 20px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .d {
    color: var(--ink);
  }

  .q {
    color: var(--warn);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .float {
    position: absolute;
    top: 8px;
    left: calc(var(--x) + 14px);
    display: grid;
    gap: 1px;
    padding: 6px 8px;
    background: var(--glass-strong);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink2);
    pointer-events: none;
    white-space: nowrap;
    z-index: 2;
  }

  .float.left {
    left: auto;
    right: calc(100% - var(--x) + 14px);
  }

  .float b {
    color: var(--ink);
    font-weight: 500;
  }

  .float i {
    margin-left: 6px;
    font-style: normal;
  }
</style>
