<script lang="ts">
  /**
   * 공용 산점도 — 두 축(눈금 · 이름) + 올리면(손가락은 누르면) 가장 가까운 점의 값. LineChart 와 같은 결(축 글자 · 툴팁 · 키보드).
   * 복기 귀인의 MFE/MAE(거래마다 서버 bp)처럼 점 하나가 한 사실인 그림에 쓴다.
   *
   * props
   * - `points`  점 목록 `{ id, x, y, tone?, title, lines? }` — 좌표는 서버 값(표시 단위로 나눈 수), `title`·`lines` 는 툴팁 글자.
   * - `xFormat`·`yFormat` 축 눈금·툴팁 글자. `xLabel`·`yLabel` 축 이름.
   * - `height` 그림 높이 px(기본 220). 너비는 칸을 따라 늘어난다(가로 넘침 없음).
   * - `zero`   0 선을 점선으로 그린다(기본 true).
   * - `label`  스크린리더 이름(필수) · `empty` 점이 없을 때 틀 가운데 흐린 말.
   * - `onpick` 점을 고르면(클릭·Enter) 그 id.
   * 값·판정은 만들지 않는다 — 좌표·눈금 글자만(lineChart.ts `yScale`).
   */
  import { yScale, type LineTone, type ScatterPoint } from './lineChart';

  let {
    points,
    height = 220,
    xFormat = (v: number) => v.toLocaleString('ko-KR'),
    yFormat = (v: number) => v.toLocaleString('ko-KR'),
    xTickFormat = null,
    yTickFormat = null,
    xLabel,
    yLabel,
    zero = true,
    label,
    empty = '값 없음',
    onpick = null,
  }: {
    points: readonly ScatterPoint[];
    height?: number;
    xFormat?: (v: number) => string;
    yFormat?: (v: number) => string;
    xTickFormat?: ((v: number) => string) | null;
    yTickFormat?: ((v: number) => string) | null;
    xLabel: string;
    yLabel: string;
    zero?: boolean;
    label: string;
    empty?: string;
    onpick?: ((id: string) => void) | null;
  } = $props();

  const TONE: Record<LineTone, string> = {
    ink: 'var(--ink)',
    up: 'var(--up)',
    down: 'var(--down)',
    muted: 'var(--ink3)',
    accent: 'var(--accent)',
    warn: 'var(--warn)',
    gold: 'var(--ma-20)',
  };

  let measured = $state(0);
  let box = $state<HTMLDivElement | null>(null);
  $effect(() => {
    if (box && measured === 0) measured = Math.round(box.getBoundingClientRect().width);
  });
  const NOMINAL_W = 640;
  const width = $derived(measured > 0 ? measured : NOMINAL_W);
  let hover = $state<number | null>(null);
  let pinned = $state(false);

  const PAD_TOP = 22;
  const PAD_BOTTOM = 34;
  const PAD_RIGHT = 12;

  const xTick = $derived(xTickFormat ?? xFormat);
  const yTick = $derived(yTickFormat ?? yFormat);
  const valid = $derived(points.filter((p) => Number.isFinite(p.x) && Number.isFinite(p.y)));
  const xs = $derived.by(() => {
    if (!valid.length) return null;
    const v = valid.map((p) => p.x).concat(zero ? [0] : []);
    return yScale(Math.min(...v), Math.max(...v), width >= 480 ? 5 : 3);
  });
  const ys = $derived.by(() => {
    if (!valid.length) return null;
    const v = valid.map((p) => p.y).concat(zero ? [0] : []);
    return yScale(Math.min(...v), Math.max(...v), 4);
  });
  const padLeft = $derived(ys ? Math.min(96, Math.max(40, Math.max(...ys.ticks.map((t) => yTick(t).length)) * 7 + 12)) : 40);
  const plotW = $derived(Math.max(0, width - padLeft - PAD_RIGHT));
  const plotH = $derived(Math.max(0, height - PAD_TOP - PAD_BOTTOM));
  const px = (v: number) => (xs ? padLeft + ((v - xs.lo) / (xs.hi - xs.lo || 1)) * plotW : padLeft);
  const py = (v: number) => (ys ? PAD_TOP + (1 - (v - ys.lo) / (ys.hi - ys.lo || 1)) * plotH : PAD_TOP);

  let svg = $state<SVGSVGElement | null>(null);

  function nearest(ev: PointerEvent): number | null {
    if (!svg || !valid.length) return null;
    const r = svg.getBoundingClientRect();
    const k = r.width > 0 ? width / r.width : 1;
    const mx = (ev.clientX - r.left) * k;
    const my = (ev.clientY - r.top) * k;
    let best = 0;
    let dist = Infinity;
    valid.forEach((p, i) => {
      const d = (px(p.x) - mx) ** 2 + (py(p.y) - my) ** 2;
      if (d < dist) {
        dist = d;
        best = i;
      }
    });
    return best;
  }

  function onMove(ev: PointerEvent) {
    if (ev.pointerType !== 'mouse' && !pinned) return;
    const i = nearest(ev);
    if (i !== null) hover = i;
  }

  function onDown(ev: PointerEvent) {
    const i = nearest(ev);
    if (i === null) return;
    if (ev.pointerType === 'mouse') {
      if (onpick) onpick(valid[i].id);
      return;
    }
    if (pinned && hover === i) {
      pinned = false;
      hover = null;
      return;
    }
    pinned = true;
    hover = i;
  }

  function onLeave(ev: PointerEvent) {
    if (ev.pointerType === 'mouse' && !pinned) hover = null;
  }

  function onKey(ev: KeyboardEvent) {
    if (!valid.length) return;
    if (ev.key === 'ArrowRight' || ev.key === 'ArrowLeft') {
      ev.preventDefault();
      const step = ev.key === 'ArrowRight' ? 1 : -1;
      hover = hover === null ? (step > 0 ? 0 : valid.length - 1) : (hover + step + valid.length) % valid.length;
    } else if (ev.key === 'Enter' && hover !== null && onpick) {
      onpick(valid[hover].id);
    } else if (ev.key === 'Escape') {
      hover = null;
      pinned = false;
    }
  }

  const tipLeft = $derived(hover === null || !valid[hover] ? 0 : px(valid[hover].x));
  const tipTop = $derived(hover === null || !valid[hover] ? 0 : py(valid[hover].y));
  const tipFlip = $derived(tipLeft > width * 0.55);
  /** 점이 위쪽에 있으면 툴팁을 점 아래로(그림 밖 글자를 덮지 않게). */
  const tipBelow = $derived(tipTop < height * 0.45);
  const aria = $derived(valid.length ? `${label} — 점 ${valid.length}개. 좌우 화살표로 점별 값` : `${label} — ${empty}`);
</script>

<div class="sc" bind:this={box} bind:clientWidth={measured} style:height="{height}px">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <svg
    bind:this={svg}
    width={measured > 0 ? width : '100%'}
    viewBox="0 0 {width} {height}"
    preserveAspectRatio="xMinYMin meet"
    {height}
    role="img"
    aria-label={aria}
    tabindex="0"
    onpointermove={onMove}
    onpointerdown={onDown}
    onpointerleave={onLeave}
    onkeydown={onKey}
    onblur={() => {
      if (!pinned) hover = null;
    }}
  >
    {#if xs && ys}
      {#each ys.ticks as t (t)}
        <line class="grid" x1={padLeft} x2={width - PAD_RIGHT} y1={py(t)} y2={py(t)} />
        <text class="yt" x={padLeft - 6} y={py(t)} dy="0.32em" text-anchor="end">{yTick(t)}</text>
      {/each}
      {#each xs.ticks as t (t)}
        <text class="xt" x={px(t)} y={PAD_TOP + plotH + 14} text-anchor="middle">{xTick(t)}</text>
      {/each}
      {#if zero}
        <line class="zero" x1={padLeft} x2={width - PAD_RIGHT} y1={py(0)} y2={py(0)} />
        <line class="zero" x1={px(0)} x2={px(0)} y1={PAD_TOP} y2={PAD_TOP + plotH} />
      {/if}
      {#each valid as p, i (p.id)}
        <circle class="pt" class:on={hover === i} cx={px(p.x)} cy={py(p.y)} r={hover === i ? 5 : 3.5} style:fill={TONE[p.tone ?? 'ink']} />
      {/each}
    {:else}
      <line class="grid" x1={padLeft} x2={width - PAD_RIGHT} y1={PAD_TOP + plotH} y2={PAD_TOP + plotH} />
      <text class="none" x={padLeft + plotW / 2} y={PAD_TOP + plotH / 2} text-anchor="middle">{empty}</text>
    {/if}
    <text class="ax" x={padLeft + plotW / 2} y={height - 4} text-anchor="middle">{xLabel}</text>
    <text class="ax" x={4} y={12} text-anchor="start">{yLabel}</text>
  </svg>
  {#if hover !== null && valid[hover]}
    {@const p = valid[hover]}
    <div class="tip" class:flip={tipFlip} class:below={tipBelow} style:left="{tipLeft}px" style:top="{tipBelow ? tipTop + 12 : Math.max(0, tipTop - 12)}px" role="status" aria-live="polite">
      <p class="tt">{p.title}</p>
      <p class="tr">{yLabel} <b>{yFormat(p.y)}</b> · {xLabel} <b>{xFormat(p.x)}</b></p>
      {#each p.lines ?? [] as line, k (k)}<p class="tl">{line}</p>{/each}
    </div>
  {/if}
</div>

<style>
  .sc {
    position: relative;
    display: block;
    width: 100%;
    min-width: 0;
  }

  svg {
    display: block;
    overflow: visible;
    touch-action: pan-y;
    cursor: crosshair;
    outline: none;
  }

  svg:focus-visible {
    outline: 1px solid var(--line2);
    outline-offset: 2px;
  }

  .grid {
    stroke: var(--line);
    stroke-width: 1;
  }

  .zero {
    stroke: var(--ink3);
    stroke-width: 1;
    stroke-dasharray: 3 4;
  }

  .pt {
    opacity: 0.85;
  }

  .pt.on {
    opacity: 1;
    stroke: var(--bg);
    stroke-width: 1.5;
  }

  text {
    font-family: var(--f-mono);
    font-size: 12px;
    fill: var(--ink3);
    font-variant-numeric: tabular-nums;
  }

  .ax,
  .none {
    font-family: var(--f-sans);
    font-size: var(--fs-12);
  }

  .tip {
    position: absolute;
    z-index: 2;
    margin-left: 12px;
    padding: 8px 10px;
    min-width: 140px;
    max-width: min(280px, 70vw);
    pointer-events: none;
    background: var(--glass-strong);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    box-shadow: var(--shadow-overlay);
    font-size: var(--fs-12);
    color: var(--ink2);
    transform: translateY(-100%);
  }

  .tip.flip {
    transform: translate(calc(-100% - 24px), -100%);
  }

  .tip.below {
    transform: none;
  }

  .tip.below.flip {
    transform: translateX(calc(-100% - 24px));
  }

  .tt {
    margin-bottom: 4px;
    color: var(--ink);
    font-weight: 500;
  }

  .tr b {
    color: var(--ink);
    font-variant-numeric: tabular-nums;
  }

  .tl {
    color: var(--ink3);
  }
</style>
