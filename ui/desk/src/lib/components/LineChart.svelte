<script lang="ts">
  /**
   * 공용 선 차트 — 축(y 눈금 · x 날짜) + 올리면 그 시점 값(크로스헤어 · 점 · 툴팁). 2026-09-27 대표님 "차트 안에 마우스를 올리면
   * 그 시점 정보가 나와야지". 계좌 성장곡선 · 세션 리포트 시장 폭 추세가 쓰고, 다른 화면도 그대로 쓸 수 있다.
   *
   * 쓰는 법
   * ```svelte
   * <LineChart
   *   series={[{ id: 'kr', label: '국장 계좌', points: [{ x: '2026-09-25', y: 30713, delta: 120 }, ...], tone: 'ink' }]}
   *   yFormat={(v) => `${v.toLocaleString()}원`}
   *   xFormat={(x) => x.slice(5).replace('-', '.')}
   *   label="국장 계좌 NAV 일별"
   * />
   * ```
   * props
   * - `series`   선 목록(`LineSeries` — lineChart.ts). 점 `y: null` = 그 날 값 없음 → 선이 끊기고 0 으로 그리지 않는다.
   *              점 `delta` = 직전 대비(서버 값)가 있으면 툴팁에 `deltaLabel` 과 함께 보인다. `note` = 툴팁의 짧은 말(사유·원천).
   * - `height`   그림 높이 px(기본 180). 너비는 칸을 따라 늘어난다(가로 넘침 없음).
   * - `yFormat`  y 값 글자(축 눈금 · 툴팁). 선마다 `format` 이 있으면 그것이 먼저.
   * - `yTickFormat` 축 눈금만 다른 서식(예: 짧은 단위). 없으면 yFormat.
   * - `xFormat`  x 글자(축 · 툴팁 머리). 없으면 원문.
   * - `deltaLabel` 툴팁 변화 이름(기본 "전일 대비").
   * - `baseline` 가로 점선 하나(예: 시작 값) — 없으면 안 그림.
   * - `label`    스크린리더 이름(필수).
   * - `empty`    값이 하나도 없을 때 틀 가운데 흐린 말.
   * 조작: 마우스 올림 = 가장 가까운 날 · 손가락 누름/끌기 = 같은 표시(다시 누르면 닫힘) · 키보드 ←/→ 로 옮기고 Esc 로 닫는다.
   * 값·판정은 만들지 않는다 — 좌표·눈금 글자만(lineChart.ts).
   */
  import { extent, linePath, nearestIndex, unionX, xAt, xLabelIndexes, yScale, type LineSeries, type LineTone } from './lineChart';

  let {
    series,
    height = 180,
    yFormat = (v: number) => v.toLocaleString('ko-KR'),
    yTickFormat = null,
    xFormat = (x: string) => x,
    deltaLabel = '전일 대비',
    baseline = null,
    label,
    empty = '값 없음',
  }: {
    series: readonly LineSeries[];
    height?: number;
    yFormat?: (v: number) => string;
    yTickFormat?: ((v: number) => string) | null;
    xFormat?: (x: string) => string;
    deltaLabel?: string;
    baseline?: number | null;
    label: string;
    empty?: string;
  } = $props();

  const TONE: Record<LineTone, string> = {
    ink: 'var(--ink)',
    up: 'var(--up)',
    down: 'var(--down)',
    muted: 'var(--ink3)',
    accent: 'var(--accent)',
    warn: 'var(--warn)',
    // 무채색 계열 옆 강조 하나(2026-10-11 — 보라는 선택·브랜드 전용이라 계열색에 쓰지 않는다).
    gold: 'var(--ma-20)',
  };

  /** 칸의 실제 폭(bind:clientWidth). 0 = 아직 못 잼 — 레이아웃 조회가 0 인 헤드리스 렌더러 포함. */
  let measured = $state(0);
  let box = $state<HTMLDivElement | null>(null);
  $effect(() => {
    if (box && measured === 0) measured = Math.round(box.getBoundingClientRect().width);
  });
  /** 폭을 못 재면 명목 폭으로 그리고 viewBox 로 칸에 맞춘다(그림은 늘 보인다). */
  const NOMINAL_W = 960;
  const width = $derived(measured > 0 ? measured : NOMINAL_W);
  /** 보이는 x 칸(null = 닫힘). */
  let hover = $state<number | null>(null);
  /** 손가락으로 연 표시 — 손가락을 떼도 남는다(다시 누르면 닫힘). */
  let pinned = $state(false);

  const PAD_TOP = 10;
  const PAD_BOTTOM = 24;
  const PAD_RIGHT = 12;

  const xs = $derived(unionX(series));
  const range = $derived(extent(series));
  const scale = $derived.by(() => {
    if (!range) return null;
    const lo = baseline !== null ? Math.min(range.lo, baseline) : range.lo;
    const hi = baseline !== null ? Math.max(range.hi, baseline) : range.hi;
    return yScale(lo, hi, height >= 160 ? 4 : 3);
  });
  const tickText = $derived(yTickFormat ?? yFormat);
  /** 왼쪽 눈금 칸 폭 — 가장 긴 눈금 글자(고정폭 글꼴 7px/자) + 여백. */
  const padLeft = $derived(scale ? Math.min(96, Math.max(36, Math.max(...scale.ticks.map((t) => tickText(t).length)) * 7 + 10)) : 36);
  const plotW = $derived(Math.max(0, width - padLeft - PAD_RIGHT));
  const plotH = $derived(Math.max(0, height - PAD_TOP - PAD_BOTTOM));

  const px = (i: number) => xAt(i, xs.length, padLeft, plotW);
  const py = (v: number) => (scale ? PAD_TOP + (1 - (v - scale.lo) / (scale.hi - scale.lo || 1)) * plotH : PAD_TOP);

  const paths = $derived(width > 0 && scale ? series.map((s) => ({ s, ...linePath(s.points, xs, px, py) })) : []);
  const xLabels = $derived(xLabelIndexes(xs.length, plotW));

  /** 툴팁 줄 — 그 x 에서 선마다 값·직전 대비·짧은 말. */
  const rows = $derived.by(() => {
    if (hover === null) return [];
    const x = xs[hover];
    return series.map((s) => {
      const p = s.points.find((q) => q.x === x) ?? null;
      const fmt = s.format ?? yFormat;
      const dfmt = s.deltaFormat ?? ((v: number) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${fmt(Math.abs(v))}`);
      return {
        s,
        value: p && p.y !== null && Number.isFinite(p.y) ? fmt(p.y) : null,
        y: p && p.y !== null && Number.isFinite(p.y) ? p.y : null,
        delta: p?.delta !== undefined && p?.delta !== null ? { v: p.delta, text: dfmt(p.delta) } : null,
        note: p?.note ?? null,
        present: p !== null,
      };
    });
  });

  let svg = $state<SVGSVGElement | null>(null);

  function locate(ev: PointerEvent): number | null {
    if (!svg || xs.length === 0) return null;
    const r = svg.getBoundingClientRect();
    const k = r.width > 0 ? width / r.width : 1;
    return nearestIndex((ev.clientX - r.left) * k, xs.length, padLeft, plotW);
  }

  function onMove(ev: PointerEvent) {
    if (ev.pointerType !== 'mouse' && !pinned) return;
    const i = locate(ev);
    if (i !== null) hover = i;
  }

  function onDown(ev: PointerEvent) {
    if (ev.pointerType === 'mouse') return;
    const i = locate(ev);
    if (i === null) return;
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
    if (xs.length === 0) return;
    if (ev.key === 'ArrowRight' || ev.key === 'ArrowLeft') {
      ev.preventDefault();
      const step = ev.key === 'ArrowRight' ? 1 : -1;
      hover = hover === null ? (step > 0 ? 0 : xs.length - 1) : Math.min(xs.length - 1, Math.max(0, hover + step));
    } else if (ev.key === 'Escape') {
      hover = null;
      pinned = false;
    }
  }

  /** 툴팁을 크로스헤어 오른쪽에 — 오른쪽 끝에 가까우면 왼쪽으로. */
  const tipLeft = $derived(hover === null ? 0 : px(hover));
  const tipFlip = $derived(hover !== null && tipLeft > width * 0.6);
  const aria = $derived(
    xs.length ? `${label} — ${xFormat(xs[0])}부터 ${xFormat(xs[xs.length - 1])}까지 ${xs.length}개 시점. 좌우 화살표로 시점별 값` : `${label} — ${empty}`,
  );
</script>

<div class="lc" bind:this={box} bind:clientWidth={measured} style:height="{height}px">
  {#if width > 0}
    <!-- 그림(role=img)이지만 키보드 ←/→ 로 시점을 옮겨 값을 읽는다(aria-live 툴팁) — 포커스와 키 처리가 필요하다. -->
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
      {#if scale}
        {#each scale.ticks as t (t)}
          <line class="grid" x1={padLeft} x2={width - PAD_RIGHT} y1={py(t)} y2={py(t)} />
          <text class="yt" x={padLeft - 6} y={py(t)} dy="0.32em" text-anchor="end">{tickText(t)}</text>
        {/each}
        {#if baseline !== null}
          <line class="base" x1={padLeft} x2={width - PAD_RIGHT} y1={py(baseline)} y2={py(baseline)} />
        {/if}
        {#each paths as p (p.s.id)}
          {#if p.d}<path d={p.d} fill="none" stroke-width="1.6" stroke="#9a9a9a" style:stroke={TONE[p.s.tone ?? 'ink']} />{/if}
          {#each p.dots as [cx, cy], i (i)}<circle class="solo" {cx} {cy} r="2.5" style:fill={TONE[p.s.tone ?? 'ink']} />{/each}
        {/each}
      {:else}
        <line class="grid" x1={padLeft} x2={width - PAD_RIGHT} y1={PAD_TOP + plotH} y2={PAD_TOP + plotH} />
        <text class="none" x={padLeft + plotW / 2} y={PAD_TOP + plotH / 2} text-anchor="middle">{empty}</text>
      {/if}
      {#each xLabels as i (i)}
        <text class="xt" x={px(i)} y={height - 6} text-anchor={xs.length > 1 && i === 0 ? 'start' : xs.length > 1 && i === xs.length - 1 ? 'end' : 'middle'}>{xFormat(xs[i])}</text>
      {/each}
      {#if hover !== null && scale}
        <line class="cross" x1={px(hover)} x2={px(hover)} y1={PAD_TOP} y2={PAD_TOP + plotH} />
        {#each rows as r (r.s.id)}
          {#if r.y !== null}<circle class="hit" cx={px(hover)} cy={py(r.y)} r="3.5" style:stroke={TONE[r.s.tone ?? 'ink']} />{/if}
        {/each}
      {/if}
    </svg>
    {#if hover !== null}
      <div class="tip" class:flip={tipFlip} style:left="{tipLeft}px" role="status" aria-live="polite">
        <p class="tx">{xFormat(xs[hover])}</p>
        {#each rows as r (r.s.id)}
          {#if r.present || series.length === 1}
            <p class="tr">
              {#if series.length > 1}<span class="sw" style:background={TONE[r.s.tone ?? 'ink']}></span><span class="tl">{r.s.label}</span>{/if}
              <b class="tv">{r.value ?? '값 없음'}</b>
              {#if r.delta}<span class="td" class:up={r.delta.v > 0} class:down={r.delta.v < 0}>{deltaLabel} {r.delta.text}</span>{/if}
            </p>
            {#if r.note}<p class="tn">{r.note}</p>{/if}
          {/if}
        {/each}
      </div>
    {/if}
  {/if}
</div>

<style>
  .lc {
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

  .base {
    stroke: var(--ink3);
    stroke-width: 1;
    stroke-dasharray: 3 4;
  }

  path {
    fill: none;
    stroke-width: 1.6;
    stroke-linejoin: round;
    stroke-linecap: round;
  }

  .cross {
    stroke: var(--ink3);
    stroke-width: 1;
  }

  .hit {
    fill: var(--bg);
    stroke-width: 2;
  }

  text {
    font-family: var(--f-mono);
    font-size: 12px;
    fill: var(--ink3);
    font-variant-numeric: tabular-nums;
  }

  .none {
    font-family: var(--f-sans);
    font-size: var(--fs-12);
  }

  .tip {
    position: absolute;
    top: 0;
    z-index: 2;
    margin-left: 12px;
    padding: 8px 10px;
    min-width: 132px;
    max-width: min(280px, 70vw);
    pointer-events: none;
    background: var(--glass-strong);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    box-shadow: var(--shadow-overlay);
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .tip.flip {
    transform: translateX(calc(-100% - 24px));
  }

  .tx {
    margin-bottom: 4px;
    color: var(--ink3);
    font-variant-numeric: tabular-nums;
  }

  .tr {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
  }

  .sw {
    width: 8px;
    height: 2px;
    align-self: center;
  }

  .tv {
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    font-variant-numeric: tabular-nums;
  }

  .td {
    font-variant-numeric: tabular-nums;
  }

  .td.up {
    color: var(--up);
  }

  .td.down {
    color: var(--down);
  }

  .tn {
    margin-top: 2px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
