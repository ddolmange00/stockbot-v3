<script lang="ts">
  /**
   * 지도·자료실 > 관계망 = **관계 포커스**(DESK-1018 §3.2, 정민님 2026-10-18 결정 9 — 옛 전 종목 별자리 캔버스를 대체).
   * 고른 종목 하나를 가운데에 두고 관계가 있는 종목만 구역별로: 공급사 왼쪽 · 고객 오른쪽 · 같은 분야 위 · 테마 아래 ·
   * 같은 발행사·연계 자산 가운데 가까이 · 국장↔미장 대응 분야 오른쪽 위. 관계와 출처는 서버 값(`focusModel.ts`), 배치는 d3-force(`focusLayout.ts`).
   * 원 올림 = 확대(transform 만, 데스크 곡선 — 튐 없음, 모션 줄이기면 즉시) + 그 선만 밝게 + 출처 말풍선 · 누름 = 그 종목으로 중심 이동(지나온 길은 위 줄) ·
   * 두 번 누름 = 종목분석. 원 크기 = 시총 제곱근(시장 안에서만 비교), 선 굵기 = 서버가 준 비중(없으면 가는 선).
   */
  import { desk, demandTopics, requestRelations } from '../../../data/client.svelte';
  import type { AtlasMarket, RelationshipGraphData } from '../../../data/atlas';
  import { describeError, type AtlasTopicId } from '../../../data/protocol';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { atlasSelection } from '../selection.svelte';
  import { focusModel, ZONE_LABEL, type FocusModel, type Zone } from './focusModel';
  import { layoutFocus, type Placed } from './focusLayout';

  const MARKETS = [
    { id: 'KR' as const, label: '국장' },
    { id: 'US' as const, label: '미장' },
  ];
  const market = $derived(atlasSelection.market);
  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  $effect(() => demandTopics('atlas-focus', [graphTopic]));
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const doc = $derived(gState.env?.data && gState.env.data.market === market ? gState.env.data : null);

  let rel = $state<RelationshipGraphData | null>(null);
  let error = $state<string | null>(null);
  let trail = $state<{ market: AtlasMarket; code: string; name: string }[]>([]);
  let query = $state('');
  let hover = $state<string | null>(null);

  // 시작 종목 = 지도에서 고른 종목, 없으면 그 시장 시총 1위.
  const start = $derived.by(() => {
    if (!doc) return null;
    if (atlasSelection.code && doc.rows.some((r) => r.code === atlasSelection.code)) return atlasSelection.code;
    let best: { code: string; mcap: number } | null = null;
    for (const r of doc.rows) if (r.mcap !== null && (!best || r.mcap > best.mcap)) best = { code: r.code, mcap: r.mcap };
    return best?.code ?? doc.rows[0]?.code ?? null;
  });
  let centerCode = $state<string | null>(null);
  $effect(() => {
    if (start && (centerCode === null || !doc?.rows.some((r) => r.code === centerCode))) centerCode = start;
  });

  let seq = 0;
  $effect(() => {
    const code = centerCode;
    const m = market;
    if (!code) return;
    const mine = ++seq;
    error = null;
    void requestRelations({ market: m, code, depth: 1 }).then((out) => {
      if (mine !== seq) return;
      if (out.kind === 'ready') rel = out.env.data;
      else error = describeError(out.error);
    });
  });

  const model = $derived<FocusModel | null>(doc && rel && rel.code === centerCode && rel.market === market ? focusModel(doc, rel) : null);
  const placed = $derived<Placed[]>(model ? layoutFocus(model) : []);
  const bounds = $derived.by(() => {
    if (placed.length === 0) return { x: -300, y: -300, w: 600, h: 600 };
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const p of placed) {
      x0 = Math.min(x0, p.x - p.r - 60);
      y0 = Math.min(y0, p.y - p.r - 24);
      x1 = Math.max(x1, p.x + p.r + 60);
      y1 = Math.max(y1, p.y + p.r + 24);
    }
    return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
  });
  const zonesShown = $derived([...new Set(placed.slice(1).map((p) => p.node.zone))] as Zone[]);
  const hoverNode = $derived(placed.find((p) => p.node.key === hover) ?? null);

  function recenter(p: Placed) {
    if (p.node.zone === 'center') return;
    if (p.node.market !== market) {
      atlasSelection.market = p.node.market;
    }
    if (model) trail = [...trail, { market, code: model.center.code, name: model.center.name }].slice(-6);
    centerCode = p.node.code;
    atlasSelection.code = p.node.code;
  }
  function back(i: number) {
    const t = trail[i];
    trail = trail.slice(0, i);
    if (t.market !== market) atlasSelection.market = t.market;
    centerCode = t.code;
  }
  const matches = $derived(
    doc && query.trim().length > 0
      ? doc.rows.filter((r) => r.name.includes(query.trim()) || r.code.toUpperCase().startsWith(query.trim().toUpperCase())).slice(0, 8)
      : [],
  );
  const stroke = (p: Placed) => (p.node.strength === null ? 1 : Math.min(6, 1 + Math.sqrt(Math.max(0, p.node.strength))));
  const pctColor = (code: string) => {
    const row = doc?.rows.find((r) => r.code === code);
    const v = row?.ret[0] ?? null;
    return v === null ? 'var(--s2)' : v >= 0 ? 'var(--up)' : 'var(--down)';
  };
</script>

<div class="focus">
  <div class="bar">
    <Segmented label="시장" options={MARKETS} value={market} onchange={(m) => { atlasSelection.market = m; centerCode = null; trail = []; }} />
    <label class="search">
      <span class="dim">종목</span>
      <input type="search" bind:value={query} placeholder="이름·코드" />
      {#if matches.length > 0}
        <ul class="hits">
          {#each matches as r (r.code)}
            <li><button type="button" onclick={() => { centerCode = r.code; atlasSelection.code = r.code; trail = []; query = ''; }}>{r.name} <span class="dim">{r.code}</span></button></li>
          {/each}
        </ul>
      {/if}
    </label>
    {#if trail.length > 0}
      <nav class="trail" aria-label="지나온 중심">
        {#each trail as t, i (t.code + i)}<button type="button" onclick={() => back(i)}>{t.name}</button> ›{/each}
        <span>{model?.center.name ?? ''}</span>
      </nav>
    {/if}
  </div>

  {#if !doc}
    <SkLines lines={8} />
  {:else if error}
    <p class="dim">관계를 읽지 못함 — {error}</p>
  {:else if !model}
    <SkLines lines={8} />
  {:else}
    <p class="note dim">
      {model.center.name}({model.center.code}) 과 관계가 있는 종목 {model.nodes.length}개 — {zonesShown.map((z) => ZONE_LABEL[z]).join(' · ') || '서버가 준 관계 없음'}{#each Object.entries(model.cut) as [z, n] (z)} · {ZONE_LABEL[z as Zone]} {n}개 더 있음(상위 12){/each}
    </p>
    <div class="stage">
      <svg viewBox="{bounds.x} {bounds.y} {bounds.w} {bounds.h}" role="img" aria-label="관계 포커스">
        {#each placed.slice(1) as p (p.node.key)}
          <line x1="0" y1="0" x2={p.x} y2={p.y} class="edge {p.node.zone}" class:lit={hover === p.node.key} stroke-width={stroke(p)}></line>
        {/each}
        {#each placed as p (p.node.key)}
          <g
            class="node {p.node.zone}"
            class:lit={hover === p.node.key}
            transform="translate({p.x} {p.y})"
            role="button"
            tabindex="0"
            aria-label="{p.node.name} — {p.node.basis}"
            onmouseenter={() => (hover = p.node.key)}
            onmouseleave={() => (hover = null)}
            onfocus={() => (hover = p.node.key)}
            onblur={() => (hover = null)}
            onclick={() => recenter(p)}
            ondblclick={() => router.navigate(analysisPath(p.node.market, p.node.code))}
            onkeydown={(e) => { if (e.key === 'Enter') recenter(p); }}
          >
            <g class="spring">
              <circle r={p.r} fill={pctColor(p.node.code)}></circle>
              <text y={p.r + 13} text-anchor="middle">{p.node.name}</text>
            </g>
          </g>
        {/each}
      </svg>
      {#if hoverNode && hoverNode.node.zone !== 'center'}
        <div class="tip">
          <b>{hoverNode.node.name}</b> <span class="dim">{hoverNode.node.market} {hoverNode.node.code}</span><br />
          {ZONE_LABEL[hoverNode.node.zone]} — {hoverNode.node.basis}{#if hoverNode.node.strength !== null} · 비중 {hoverNode.node.strength.toFixed(2)}%{/if}
        </div>
      {/if}
    </div>
    <p class="dim legend">색 = 20세션 수익률 부호(서버 값, 국장 관례 빨강 상승·파랑 하락) · 원 = 시총(시장 안 비교) · 선 굵기 = 공시·테마가 밝힌 비중 · 누름 = 그 종목으로 중심 이동 · 두 번 = 종목분석</p>
  {/if}
</div>

<style>
  .focus {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    align-items: center;
  }
  .search {
    position: relative;
    display: inline-flex;
    gap: 6px;
    align-items: center;
  }
  .search input {
    font: inherit;
    font-size: 13px;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    background: var(--s1);
    color: var(--ink);
    width: 160px;
  }
  .hits {
    position: absolute;
    top: 100%;
    left: 0;
    z-index: 3;
    margin: 4px 0 0;
    padding: 4px 0;
    list-style: none;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    min-width: 220px;
  }
  .hits button,
  .trail button {
    font: inherit;
    background: none;
    border: none;
    color: var(--ink);
    cursor: pointer;
    padding: 2px 8px;
    text-align: left;
  }
  .trail {
    font-size: 13px;
  }
  .note,
  .legend {
    margin: 0;
    font-size: 12px;
  }
  .dim {
    color: var(--ink2);
  }
  .stage {
    position: relative;
    width: 100%;
    height: clamp(420px, 64vh, 860px);
  }
  svg {
    width: 100%;
    height: 100%;
  }
  .edge {
    stroke: var(--line);
    transition: stroke 120ms;
  }
  .edge.lit {
    stroke: var(--ink2);
  }
  .node {
    cursor: pointer;
    outline: none;
  }
  .node .spring {
    /* 원 중심(그룹 원점) 기준 확대 — 데스크 곡선(UI.md §10, 튐 없음). */
    transform-origin: 0 0;
    transition: transform 240ms cubic-bezier(0.22, 1, 0.36, 1);
  }
  .node.lit .spring {
    transform: scale(1.6);
  }
  .node circle {
    stroke: var(--bg);
    stroke-width: 1.5;
    opacity: 0.85;
  }
  .node.center circle {
    stroke: var(--ink);
    stroke-width: 2;
    opacity: 1;
  }
  .node text {
    font-size: 11px;
    fill: var(--ink);
    pointer-events: none;
  }
  .tip {
    position: absolute;
    top: 8px;
    right: 8px;
    max-width: 320px;
    padding: 6px 10px;
    font-size: 12px;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    color: var(--ink);
  }
  @media (prefers-reduced-motion: reduce) {
    .node .spring,
    .edge {
      transition: none;
    }
  }
  @media (max-width: 760px) {
    .stage {
      height: 70vh;
    }
  }
</style>
