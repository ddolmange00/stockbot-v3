<script lang="ts">
  /**
   * 흐름 그래프 캔버스 — 엔진(`engine.ts`)을 화면에 붙인다. 한 번 누름 = 선택, 고른 것을 다시 누름 = 안으로 — 단 부모가 누름을 맡으면
   * (`onpress` 가 참: 종목 원 = 그 종목 관계망, 2026-11-03) 그쪽이 먼저. 마우스 올림 = 말풍선 + 십자, 전환 중 누름 = 바로 끝.
   * 키보드: 화살표 = 선택 이동 · Enter = 안으로 · Esc = 위로(부모가 처리). `mark(key)` = 그 원의 화면 자리 · 칠(관계망 전환의 출발점).
   */
  import { onMount } from 'svelte';
  import { reducedMotion } from '../../../shell/motion';
  import type { Mark } from '../focus/morph';
  import { FlowEngine, type Scene } from './engine';

  let {
    scene,
    motion,
    sel,
    order,
    tipFor,
    diveLabel,
    onselect,
    ondive,
    onhover,
    onpress,
  }: {
    scene: Scene;
    /** 다음 장면을 어떻게 바꿀지 — seq 가 바뀔 때만 전환한다(값만 새로 오면 그대로 바꾼다). */
    motion: { how: 'in' | 'out' | 'morph' | 'none'; key: string | null; seq: number };
    sel: string | null;
    /** 키보드 선택 순서(순위 목록 순서). */
    order: string[];
    /** 말풍선 내용(HTML 아님 — 줄 목록). */
    tipFor: (key: string) => { title: string; lines: [string, string, string?][] } | null;
    /** 고른 항목의 단추 글자(없으면 단추 없음). */
    diveLabel: (key: string) => string | null;
    onselect: (key: string | null) => void;
    ondive: (key: string) => void;
    onhover?: (key: string | null) => void;
    /** 원 누름을 부모가 맡으면 참(선택 · 안으로 대신) — 종목 원 = 관계망. */
    onpress?: (key: string) => boolean;
  } = $props();

  let wrap = $state<HTMLDivElement | undefined>(undefined);
  let canvas = $state<HTMLCanvasElement | undefined>(undefined);
  let engine: FlowEngine | null = null;
  let hov = $state<string | null>(null);
  let pos = $state<{ x: number; y: number; r: number } | null>(null);
  let hpos = $state<{ x: number; y: number; r: number } | null>(null);
  let w = $state(0);
  let lastSeq = -1;

  onMount(() => {
    if (!canvas || !wrap) return;
    engine = new FlowEngine(canvas, wrap, reducedMotion);
    engine.onSettle = () => place();
    const ro = new ResizeObserver(() => {
      if (!wrap || !engine) return;
      const r = wrap.getBoundingClientRect();
      w = r.width;
      engine.resize(r.width, r.height, window.devicePixelRatio);
      place();
    });
    ro.observe(wrap);
    // 테마가 바뀌면 다시 칠한다(색은 토큰에서 읽는다).
    const mo = new MutationObserver(() => engine?.redraw());
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'class'] });
    const mq = matchMedia('(prefers-color-scheme: dark)');
    const onMq = () => engine?.redraw();
    mq.addEventListener('change', onMq);
    apply();
    return () => {
      ro.disconnect();
      mo.disconnect();
      mq.removeEventListener('change', onMq);
      engine?.destroy();
      engine = null;
    };
  });

  function apply(): void {
    if (!engine) return;
    const how = motion.seq !== lastSeq ? motion.how : 'none';
    lastSeq = motion.seq;
    if (how !== 'none') {
      hov = null;
      onhover?.(null);
    }
    engine.sel = sel;
    engine.setScene(scene, how, motion.key);
    place();
  }

  $effect(() => {
    // 장면·전환 요청이 바뀌면 다시 놓는다.
    void scene;
    void motion.seq;
    apply();
  });

  $effect(() => {
    if (!engine) return;
    engine.sel = sel;
    if (!engine.busy) engine.draw();
    place();
  });

  /** 원의 화면(뷰포트) 자리 · 칠 — 그림에 없거나 전환 중이면 null. */
  export function mark(key: string): Mark | null {
    if (!engine || !canvas) return null;
    const p = engine.posOf(key);
    const paint = engine.paintOf(key);
    if (!p || !paint) return null;
    const c = canvas.getBoundingClientRect();
    return {
      box: { x: c.left + p.x - p.r, y: c.top + p.y - p.r, w: p.r * 2, h: p.r * 2 },
      background: paint.fill,
      shadow: `inset 0 0 0 ${paint.line}px ${paint.stroke}`,
      radius: '50%',
    };
  }

  function place(): void {
    if (!engine) return;
    pos = sel ? engine.posOf(sel) : null;
    hpos = hov ? engine.posOf(hov) : null;
  }

  function at(e: PointerEvent | MouseEvent): string | null {
    if (!canvas || !engine) return null;
    const r = canvas.getBoundingClientRect();
    return engine.hit(e.clientX - r.left, e.clientY - r.top);
  }

  function move(e: PointerEvent): void {
    const k = at(e);
    if (k !== hov) {
      hov = k;
      if (engine) {
        engine.hov = k;
        if (!engine.busy) engine.draw();
      }
      onhover?.(k);
      place();
    }
  }

  function leave(): void {
    if (hov === null) return;
    hov = null;
    if (engine) {
      engine.hov = null;
      if (!engine.busy) engine.draw();
    }
    onhover?.(null);
    place();
  }

  function down(): void {
    if (engine?.busy) engine.finish();
  }

  function click(e: MouseEvent): void {
    const k = at(e);
    if (!k) return;
    if (onpress?.(k)) return;
    if (k === sel && diveLabel(k)) ondive(k);
    else onselect(k);
  }

  function key(e: KeyboardEvent): void {
    if (!order.length) return;
    const i = sel ? order.indexOf(sel) : -1;
    if (e.key === 'ArrowDown' || e.key === 'ArrowRight') {
      e.preventDefault();
      onselect(order[(i + 1) % order.length]);
    } else if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') {
      e.preventDefault();
      onselect(order[(i - 1 + order.length) % order.length]);
    } else if (e.key === 'Enter' && sel && diveLabel(sel)) {
      e.preventDefault();
      ondive(sel);
    }
  }

  const tipData = $derived(hov && hov !== null ? tipFor(hov) : null);
  const dive = $derived(sel ? diveLabel(sel) : null);
  // 고른 원의 오른쪽(넘치면 왼쪽) · 다른 원 말풍선이 떠 있으면 비켜 준다.
  const diveStyle = $derived(pos && !(hov && hov !== sel) ? `transform: translate(${Math.round(pos.x + pos.r + 12 + 170 > w ? pos.x - pos.r - 12 - 170 : pos.x + pos.r + 12)}px, ${Math.round(pos.y + pos.r * 0.35 + 6)}px)` : null);
  const tipStyle = $derived(hpos ? `transform: translate(${Math.round(hpos.x + hpos.r + 14 + 230 > w ? hpos.x - hpos.r - 14 - 230 : hpos.x + hpos.r + 14)}px, ${Math.round(Math.max(4, hpos.y - 60))}px)` : null);
</script>

<div class="fc" bind:this={wrap}>
  <canvas
    bind:this={canvas}
    tabindex="0"
    aria-label="흐름 그래프 — 화살표로 고르고 Enter 로 안으로"
    onpointermove={move}
    onpointerleave={leave}
    onpointerdown={down}
    onclick={click}
    onkeydown={key}
    class:hot={hov !== null}
  ></canvas>
  {#if tipData && tipStyle}
    <div class="tip" style={tipStyle} role="tooltip">
      <p class="t">{tipData.title}</p>
      <dl>
        {#each tipData.lines as l (l[0])}
          <dt>{l[0]}</dt><dd class={l[2] ?? ''}>{l[1]}</dd>
        {/each}
      </dl>
    </div>
  {/if}
  {#if dive && diveStyle}
    <button type="button" class="dive" style={diveStyle} onclick={() => sel && ondive(sel)}>{dive} <span aria-hidden="true">→</span></button>
  {/if}
</div>

<style>
  .fc {
    position: relative;
    width: 100%;
    height: 100%;
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
    touch-action: manipulation;
  }

  canvas.hot {
    cursor: pointer;
  }

  canvas:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: -2px;
  }

  .tip {
    position: absolute;
    left: 0;
    top: 0;
    z-index: 3;
    width: 230px;
    padding: 10px 12px;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    box-shadow: var(--shadow-overlay);
    pointer-events: none;
    font-size: var(--fs-13);
  }

  .tip .t {
    font-weight: 600;
    color: var(--ink);
    margin-bottom: 4px;
  }

  .tip dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 12px;
  }

  .tip dt {
    color: var(--ink3);
  }

  .tip dd {
    text-align: right;
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    color: var(--ink);
  }

  .tip dd.up {
    color: var(--up);
  }

  .tip dd.down {
    color: var(--down);
  }

  .tip dd.muted {
    color: var(--ink3);
    font-family: var(--f-sans);
  }

  .dive {
    position: absolute;
    left: 0;
    top: 0;
    z-index: 2;
    height: 30px;
    padding: 0 12px;
    border-radius: 999px;
    background: var(--ink);
    color: var(--bg);
    font-size: var(--fs-13);
    font-weight: 600;
    white-space: nowrap;
  }

  .dive:hover span {
    display: inline-block;
    transform: translateX(2px);
  }
</style>
