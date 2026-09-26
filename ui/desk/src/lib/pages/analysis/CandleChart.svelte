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
</script>

<script lang="ts">
  /**
   * 일봉 캔들 차트(캔버스) — 서버 봉을 그대로 그린다(§5.4 A1 · 차트 탭 · P-01 미니).
   * 한국 관례 색(상승 빨강 · 하락 파랑), 마지막 종가 점선 + 축 태그, 서버 레벨 선 + 오른쪽 이름표, 거래량 막대, 공시 핀.
   * 상호작용(interactive): 드래그 이동 · 휠 확대 · 더블클릭 복귀 · 봉 위에 올리면 그 봉의 원값 판독줄 · 레벨 위에 올리면 `onlevel`.
   * 지표·패턴·지지/저항은 그리지 않는다(생산자 값이 없는 선을 화면이 만들지 않는다).
   */
  import { onMount } from 'svelte';
  import type { Bar } from '../../data/instrument';
  import { clampWindow, decimals, plotBars, priceRange, ticks } from './chart';

  let {
    bars,
    levels = [],
    marks = [],
    height = 360,
    interactive = true,
    initialSpan = 120,
    label,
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
    onlevel?: (key: string | null) => void;
    onmark?: (id: string) => void;
  } = $props();

  const AXIS_W = 72;
  const DATE_H = 18;

  let host: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let width = $state(0);
  const plot = $derived(plotBars(bars));
  const digits = $derived(decimals(bars));
  const fmt = $derived(new Intl.NumberFormat('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits }));
  let end = $state(Number.POSITIVE_INFINITY);
  let span = $state(120);
  let hover = $state<number | null>(null);
  let hoverLevel: string | null = null;

  $effect(() => {
    // 봉이 바뀌면(다른 종목) 처음 보기로.
    void bars;
    end = Number.POSITIVE_INFINITY;
    span = initialSpan;
  });

  const view = $derived(clampWindow(plot.length, Number.isFinite(end) ? end : plot.length, span));
  const visible = $derived(plot.slice(view.from, view.to));
  const levelPrices = $derived(levels.map((l) => Number(l.price)).filter((n) => Number.isFinite(n)));
  const range = $derived(priceRange(visible, levelPrices));
  const volH = $derived(interactive ? Math.round(height * 0.16) : Math.round(height * 0.18));
  const priceH = $derived(height - volH - DATE_H);
  const plotW = $derived(Math.max(0, width - AXIS_W));
  const step = $derived(visible.length ? plotW / visible.length : 0);

  function y(price: number): number {
    return 4 + (1 - (price - range.lo) / (range.hi - range.lo || 1)) * (priceH - 8);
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
      bg: v('--bg', '#0b0b0c'),
      accent: v('--accent', '#b69cff'),
      ok: v('--ok', '#34d1a4'),
      warn: v('--warn', '#f5a524'),
      mono: v('--f-mono', 'monospace'),
    };
  }

  function toneColor(c: ReturnType<typeof colors>, tone: Level['tone']): string {
    return tone === 'entry' ? c.accent : tone === 'stop' ? c.warn : tone === 'target' ? c.ok : c.ink2;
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
    // 날짜 축(처음·가운데·끝)
    ctx.fillStyle = c.ink3;
    const dateY = priceH + DATE_H / 2;
    if (visible.length) {
      const picks = interactive ? [0, Math.floor(visible.length / 2), visible.length - 1] : [0, visible.length - 1];
      picks.forEach((i, k) => {
        ctx.textAlign = k === 0 ? 'left' : k === picks.length - 1 ? 'right' : 'center';
        ctx.fillText(visible[i].bar.date, Math.min(Math.max(i * step + step / 2, 0), plotW), dateY);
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
    // 서버 레벨
    ctx.setLineDash([4, 3]);
    for (const l of levels) {
      const p = Number(l.price);
      if (!Number.isFinite(p) || p < range.lo || p > range.hi) continue;
      const ly = Math.round(y(p)) + 0.5;
      const col = toneColor(c, l.tone);
      ctx.strokeStyle = col;
      ctx.beginPath();
      ctx.moveTo(0, ly);
      ctx.lineTo(plotW, ly);
      ctx.stroke();
      ctx.fillStyle = col;
      ctx.textAlign = 'right';
      ctx.fillText(l.label, plotW - 4, ly - 8);
    }
    // 마지막 종가 점선 + 축 태그
    const last = visible.at(-1);
    if (last) {
      const ly = Math.round(y(last.c)) + 0.5;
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
      ctx.fillText(last.bar.close, plotW + 6, ly);
    }
    ctx.setLineDash([]);
    // 올린 봉 세로선
    if (hover !== null && hover >= 0 && hover < visible.length) {
      const x = Math.round(hover * step + step / 2) + 0.5;
      ctx.strokeStyle = c.ink3;
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, priceH);
      ctx.stroke();
    }
  }

  $effect(() => {
    // 그림에 쓰는 값이 바뀔 때마다 한 번 그린다.
    void [visible, levels, marks, width, height, hover, range];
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
  let drag: { x: number; end: number; moved: boolean } | null = null;

  function indexAt(clientX: number): number | null {
    const r = canvas.getBoundingClientRect();
    const x = clientX - r.left;
    if (x < 0 || x > plotW || step <= 0) return null;
    return Math.min(visible.length - 1, Math.floor(x / step));
  }

  function onpointerdown(e: PointerEvent) {
    if (!interactive) return;
    drag = { x: e.clientX, end: view.to, moved: false };
    canvas.setPointerCapture(e.pointerId);
  }

  function onpointermove(e: PointerEvent) {
    if (drag && step > 0) {
      const shift = Math.round((drag.x - e.clientX) / step);
      if (shift !== 0) drag.moved = true;
      end = drag.end + shift;
      return;
    }
    hover = indexAt(e.clientX);
    if (interactive && onlevel) {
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
    drag = null;
    if (wasDrag || !onmark) return;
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

  const hovered = $derived(hover !== null ? (visible[hover]?.bar ?? null) : null);
  const shown = $derived(hovered ?? visible.at(-1)?.bar ?? null);
</script>

<div class="chart" bind:this={host}>
  {#if interactive}
    <p class="readout tnum" aria-live="off">
      {#if shown}
        <span class="d">{shown.date}</span>
        <span>시 {shown.open}</span><span>고 {shown.high}</span><span>저 {shown.low}</span><span>종 {shown.close}</span>
        <span>거래량 {shown.volume.toLocaleString('en-US')}</span>
        {#if shown.quality !== 'HEALTHY'}<span class="q">품질 {shown.quality}</span>{/if}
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
    onpointerleave={() => {
      hover = null;
      if (hoverLevel !== null) {
        hoverLevel = null;
        onlevel?.(null);
      }
    }}
    ondblclick={reset}
    class:interactive
  ></canvas>
  </div>
</div>

<style>
  .chart {
    display: grid;
    gap: 4px;
    min-width: 0;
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
</style>
