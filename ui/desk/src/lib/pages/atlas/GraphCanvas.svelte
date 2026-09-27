<script lang="ts">
  /**
   * 관계망 캔버스(§21.1) — `graph.ts` 가 만든 노드·선을 SVG 로 그리기만 한다.
   * 클릭 = 선택(`onselect`), 더블클릭(종목) = 종목분석(`onopen`). 중심 이동은 이 컴포넌트가 하지 않는다.
   * 선택이 있으면 그 노드에 닿는 선과 이웃만 진하게, 나머지는 흐리게.
   */
  import type { Graph, GNode } from './graph';
  import { highlight, pctText, tone } from './graph';

  let {
    graph,
    selected,
    label,
    onselect,
    onopen,
  }: {
    graph: Graph;
    selected: string | null;
    label: string;
    onselect: (id: string | null) => void;
    onopen: (node: GNode) => void;
  } = $props();

  const lit = $derived(highlight(graph, selected));
  const byId = $derived(new Map(graph.nodes.map((n) => [n.id, n])));

  /** 선 경로 — 대응선은 곡선, 나머지는 직선. 양끝은 원 직전에서 멈춘다(§9 009 Asterism). */
  function pathOf(aId: string, bId: string, curved: boolean): string {
    const a = byId.get(aId);
    const b = byId.get(bId);
    if (!a || !b) return '';
    const d = Math.hypot(b.x - a.x, b.y - a.y) || 1;
    const ux = (b.x - a.x) / d;
    const uy = (b.y - a.y) / d;
    const x1 = a.x + ux * (a.r + 2);
    const y1 = a.y + uy * (a.r + 2);
    const x2 = b.x - ux * (b.r + 2);
    const y2 = b.y - uy * (b.r + 2);
    if (!curved) return `M${x1.toFixed(1)} ${y1.toFixed(1)} L${x2.toFixed(1)} ${y2.toFixed(1)}`;
    const mx = (x1 + x2) / 2;
    const my = (y1 + y2) / 2 - Math.min(80, d * 0.18);
    return `M${x1.toFixed(1)} ${y1.toFixed(1)} Q${mx.toFixed(1)} ${my.toFixed(1)} ${x2.toFixed(1)} ${y2.toFixed(1)}`;
  }

  function nodeTitle(n: GNode): string {
    const v = pctText(n.value, '%p');
    const value = n.valueMeaning ? ` · ${n.valueMeaning} ${v ?? `값 없음${n.valueBlank ? ` — ${n.valueBlank}` : ''}`}` : '';
    return `${n.label}${n.sub ? ` (${n.sub})` : ''}${value}`;
  }

  function key(e: KeyboardEvent, n: GNode): void {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      onselect(n.id);
    }
  }

  /** 섹터·분야 이름은 점 아래(양옆으로 나가는 선과 겹치지 않게), 종목은 바깥쪽. */
  const labelSide = (n: GNode): 'start' | 'end' | 'middle' =>
    n.kind === 'sector' || n.kind === 'field' ? 'middle' : n.x < graph.width / 2 ? 'end' : 'start';
</script>

<svg viewBox="0 0 {graph.width} {graph.height}" role="group" aria-label={label} class:dim-rest={lit !== null}>
  {#each graph.edges as e (e.id)}
    <path class="edge {e.kind}" class:dashed={e.dashed} class:lit={lit?.edges.has(e.id)} d={pathOf(e.a, e.b, e.kind === 'CROSS_MARKET_FIELD')}>
      <title>{e.basis ?? e.kind}</title>
    </path>
  {/each}
  {#each graph.nodes as n (n.id)}
    {@const side = labelSide(n)}
    {@const dx = side === 'end' ? -(n.r + 6) : side === 'start' ? n.r + 6 : 0}
    {@const dy = side === 'middle' ? n.r + 16 : 4}
    <g
      class="node {n.kind} tone-{n.value === null && n.valueMeaning === null ? 'plain' : tone(n.value)}"
      class:center={n.center}
      class:selected={selected === n.id}
      class:lit={lit?.nodes.has(n.id)}
      role="button"
      tabindex="0"
      aria-pressed={selected === n.id}
      aria-label={nodeTitle(n)}
      data-node={n.id}
      onclick={() => onselect(n.id)}
      ondblclick={() => onopen(n)}
      onkeydown={(ev) => key(ev, n)}
    >
      <title>{nodeTitle(n)}</title>
      {#if n.kind === 'field' || n.kind === 'fund'}
        <rect x={n.x - n.r} y={n.y - n.r} width={n.r * 2} height={n.r * 2} rx={n.kind === 'fund' ? 2 : 4} />
      {:else}
        <circle cx={n.x} cy={n.y} r={n.r} />
      {/if}
      {#if n.kind !== 'instrument' || n.center || n.r >= 5}
        <text class="label" x={n.x + dx} y={n.y + dy} text-anchor={side}>{n.label}</text>
        {#if n.sub && (n.kind !== 'instrument' || n.center)}
          <text class="sub" x={n.x + dx} y={n.y + dy + 13} text-anchor={side}>{n.sub}</text>
        {/if}
      {/if}
    </g>
  {/each}
</svg>

<style>
  svg {
    width: 100%;
    height: auto;
    display: block;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .edge {
    stroke: var(--line2);
    stroke-width: 1.1;
    fill: none;
    transition: opacity 120ms ease;
  }

  .edge.dashed {
    stroke-dasharray: 5 4;
  }

  .edge.CROSS_MARKET_FIELD {
    stroke: var(--ink3);
  }

  .edge.lit {
    stroke: var(--ink);
    stroke-width: 1.6;
  }

  .dim-rest .edge:not(.lit) {
    opacity: 0.18;
  }

  .dim-rest .node:not(.lit) {
    opacity: 0.25;
  }

  .node {
    cursor: pointer;
    transition: opacity 120ms ease;
  }

  .node circle,
  .node rect {
    fill: var(--ink3);
    stroke: var(--bg);
    stroke-width: 1;
  }

  .node.sector circle {
    fill: var(--ink);
  }

  .node.field rect {
    fill: var(--s2, var(--ink3));
    stroke: var(--ink2);
  }

  .node.fund rect {
    fill: none;
    stroke: var(--ink2);
    stroke-dasharray: 3 2;
  }

  .node.tone-up3 circle,
  .node.tone-up3 rect {
    fill: var(--up);
  }

  .node.tone-up2 circle,
  .node.tone-up2 rect {
    fill: var(--up);
    fill-opacity: 0.65;
  }

  .node.tone-up1 circle,
  .node.tone-up1 rect {
    fill: var(--up);
    fill-opacity: 0.3;
  }

  .node.tone-down1 circle,
  .node.tone-down1 rect {
    fill: var(--down);
    fill-opacity: 0.3;
  }

  .node.tone-down2 circle,
  .node.tone-down2 rect {
    fill: var(--down);
    fill-opacity: 0.65;
  }

  .node.tone-down3 circle,
  .node.tone-down3 rect {
    fill: var(--down);
  }

  .node.tone-none circle,
  .node.tone-none rect {
    fill: none;
    stroke: var(--ink3);
    stroke-dasharray: 2 2;
  }

  .node.center circle,
  .node.center rect {
    stroke: var(--ink);
    stroke-width: 2;
  }

  .node.selected circle,
  .node.selected rect {
    stroke: var(--accent);
    stroke-width: 2.5;
  }

  .node:focus-visible {
    outline: none;
  }

  .node:focus-visible circle,
  .node:focus-visible rect {
    stroke: var(--accent);
    stroke-width: 2.5;
  }

  .label {
    font-size: 12px;
    fill: var(--ink);
  }

  .node.instrument:not(.center) .label {
    font-size: 11px;
    fill: var(--ink2);
  }

  .node.sector .label,
  .node.center .label {
    font-weight: 600;
  }

  .sub {
    font-size: 10px;
    fill: var(--ink3);
  }
</style>
