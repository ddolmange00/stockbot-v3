<script lang="ts">
  /**
   * 지도·자료실 > 관계망 = **관계 포커스**(DESK-1018 §3.2, 정민님 2026-10-18 결정 9 · TERDIEN 시안 AtlasRelation 10-19).
   * 고른 종목 하나를 가운데에 두고 관계가 있는 종목만 구역별로: 공급사 왼쪽 · 고객 오른쪽 · 같은 분야 위 · 테마 아래 ·
   * 국장↔미장 짝 오른쪽 위 · 같은 발행사·연계 자산 가운데 가까이. 관계와 출처는 서버 값(`focusModel.ts`), 배치는 구역 격자(`focusLayout.ts`).
   * 오른쪽 = 관계 목록(종류 · 이름 · 20세션 · 출처). 점 올림 = 1.6배(transform 240ms 데스크 곡선) + 그 선만 굵게(120ms) + 출처 말풍선,
   * 목록 줄 올림도 같은 강조 · 누름 = 그 종목으로 중심 이동(지나온 길은 위 줄) · 두 번 누름 = 종목분석. 모션 줄이기 = 즉시.
   * 점 크기 = 시총 제곱근(관계 종목 안 비교), 색·글자 = 20세션 수익률(서버 rows.ret[0]) 부호.
   */
  import { untrack } from 'svelte';
  import { desk, demandTopics, requestRelations, retryTopic } from '../../../data/client.svelte';
  import type { AtlasMarket, RelationshipGraphData } from '../../../data/atlas';
  import { currentError, describeError, type AtlasTopicId } from '../../../data/protocol';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import FactList, { type Fact } from '../../../widgets/FactList.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import { atlasSelection } from '../selection.svelte';
  import { focusModel, focusPhase, ZONE_LABEL, type FocusModel, type Zone } from './focusModel';
  import { HALF_H, HALF_W, layoutFocus, zoneHead, type Placed } from './focusLayout';

  const MARKETS = [
    { id: 'KR' as const, label: '국장' },
    { id: 'US' as const, label: '미장' },
  ];
  /** 구역 짧은 이름(목록 첫 칸 · 무대 머리). */
  const KIND: Record<Zone, string> = { center: '중심', supplier: '공급사', customer: '고객', peer: '같은 분야', theme: '테마', near: '연계', cross: 'KR↔US 짝' };
  /** 브리핑 시장(v2 — 주면 시장 선택을 그리지 않고 브리핑 머리의 국장 · 미장을 따른다). */
  let { market: driven }: { market?: AtlasMarket } = $props();
  const market = $derived(atlasSelection.market);
  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  $effect(() => demandTopics('atlas-focus', [graphTopic]));
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const doc = $derived(gState.env?.data && gState.env.data.market === market ? gState.env.data : null);

  let rel = $state<RelationshipGraphData | null>(null);
  let error = $state<string | null>(null);
  let trail = $state<{ market: AtlasMarket; code: string; name: string }[]>([]);
  // 브리핑 시장을 바꾸면 그 시장 관계망으로(중심 · 지나온 길 비움). 짝 종목을 눌러 다른 시장으로 건너가면 브리핑 시장도 따라간다.
  $effect(() => {
    const m = driven;
    if (m === undefined || m === untrack(() => atlasSelection.market)) return;
    atlasSelection.market = m;
    centerCode = null;
    trail = [];
  });
  $effect(() => {
    const m = atlasSelection.market;
    const d = untrack(() => driven);
    if (d !== undefined && m !== d) router.setBriefMarket(m);
  });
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
  // 지도 문서가 실패했으면 뼈대 대신 그 오류와 다시 시도(focusPhase).
  const phase = $derived(focusPhase(doc !== null, currentError(gState), error, model !== null));
  const placed = $derived<Placed[]>(model ? layoutFocus(model) : []);
  const zonesShown = $derived([...new Set(placed.slice(1).map((p) => p.node.zone))] as Exclude<Zone, 'center'>[]);
  const hoverNode = $derived(placed.find((p) => p.node.key === hover) ?? null);
  const counts = $derived.by(() => {
    const m = new Map<Zone, number>();
    for (const p of placed.slice(1)) m.set(p.node.zone, (m.get(p.node.zone) ?? 0) + 1);
    return m;
  });

  function recenter(p: Placed) {
    if (p.node.zone === 'center') return;
    if (p.node.market !== market) {
      atlasSelection.market = p.node.market;
    }
    if (model) trail = [...trail, { market, code: model.center.code, name: model.center.name }].slice(-6);
    centerCode = p.node.code;
    atlasSelection.code = p.node.code;
    hover = null;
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

  /** 20세션 수익률(서버 값) — 다른 시장 종목은 이 시장 문서에 없어 null. */
  const ret20 = (p: Placed): number | null => (p.node.market === doc?.market ? (doc.rows.find((r) => r.code === p.node.code)?.ret[0] ?? null) : null);
  const tone = (v: number | null) => (v === null ? 'none' : v >= 0 ? 'up' : 'down');
  const pct = (v: number | null) => (v === null ? '' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`);
  // ─── 폰(2026-10-26 폰 문법) — 그림은 폰에서 감춘다: 관계 한 행(이름 | 20세션, 회색 줄 = 종류 · 근거) + 누르면 아래 시트 ───
  // 시트 = 관계 · 근거 · 20세션 · 비중 + [종목분석][빠른 보기][이 종목 중심으로]. 행 누름이 곧바로 중심을 옮기지 않는다(짝 종목이면 시장까지 바뀌던 것).
  let picked = $state<Placed | null>(null);
  const MKT: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  function relFacts(p: Placed): Fact[] {
    const v = ret20(p);
    const out: Fact[] = [
      { label: '관계', value: KIND[p.node.zone] },
      { label: '근거', value: p.node.basis || null, why: '서버가 근거 문장을 싣지 않음' },
      { label: '20세션', value: v === null ? null : pct(v), tone: v === null ? null : v >= 0 ? 'up' : 'down', why: p.node.market !== market ? `${MKT[p.node.market]} 종목 — 이 시장 지도에 값 없음` : '서버가 20세션 수익률을 싣지 않음' },
    ];
    if (p.node.strength !== null) out.push({ label: '비중', value: `${p.node.strength.toFixed(2)}%` });
    out.push({ label: '시장 · 코드', value: `${MKT[p.node.market]} ${p.node.code}` });
    return out;
  }
  /** 무대 % 좌표 — 가장자리 여백(좌우 4% · 위아래 7%)을 남긴다. */
  const left = (x: number) => `${50 + (x / HALF_W) * 46}%`;
  const top = (y: number) => `${50 + (y / HALF_H) * 43}%`;
  const lx = (x: number) => (x / HALF_W) * 0.46 * 960;
  const ly = (y: number) => (y / HALF_H) * 0.43 * 560;
</script>

<div class="focus">
  <p class="sum">
    <span class="lamp" aria-hidden="true"></span>
    {#if model}
      <b>{model.center.name}</b> 관계 <b class="m">{model.nodes.length}</b>
      {#each zonesShown as z (z)}<span class="part">{KIND[z]} <b class="m">{counts.get(z) ?? 0}</b>{#if model.cut[z]}<span class="mu"> +{model.cut[z]}</span>{/if}</span>{/each}
      {#if model.nodes.length === 0}<span class="part">서버가 준 관계 없음</span>{/if}
    {:else}
      관계망
    {/if}
  </p>

  <div class="bar">
    {#if driven === undefined}<Segmented label="시장" options={MARKETS} value={market} onchange={(m) => { atlasSelection.market = m; centerCode = null; trail = []; }} />{/if}
    <label class="search">
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="M20 20l-3.5-3.5"></path></svg>
      <span class="sr">중심 종목 바꾸기</span>
      <input type="search" bind:value={query} placeholder={model ? `${model.center.name} ${model.center.code}` : '이름·코드'} />
      {#if matches.length > 0}
        <ul class="hits">
          {#each matches as r (r.code)}
            <li><button type="button" onclick={() => { centerCode = r.code; atlasSelection.code = r.code; trail = []; query = ''; }}>{r.name} <span class="mu">{r.code}</span></button></li>
          {/each}
        </ul>
      {/if}
    </label>
    {#if trail.length > 0}
      <nav class="trail" aria-label="지나온 중심">
        {#each trail as t, i (t.code + i)}<button type="button" onclick={() => back(i)}>{t.name}</button><span class="sep">›</span>{/each}
        <b>{model?.center.name ?? ''}</b>
      </nav>
    {/if}
    <span class="legend">
      <span class="lg"><i></i>공급·고객</span>
      <span class="lg"><i class="dash"></i>같은 분야</span>
      <span class="lg"><i class="dot2"></i>테마</span>
      <span class="lg"><i class="pt"></i>KR↔US 짝</span>
    </span>
  </div>

  {#if phase.kind === 'doc-error'}
    <ErrorState error={phase.error} retryAt={gState.kind === 'error' ? gState.retryAt : null} pending={gState.kind === 'loading'} onretry={() => retryTopic(graphTopic)} />
  {:else if phase.kind === 'rel-error'}
    <p class="mu">관계를 읽지 못함 — {phase.message}</p>
  {:else if !model}
    <SkLines lines={8} />
  {:else}
    <div class="body">
      <div class="stage" role="group" aria-label="{model.center.name} 관계망">
        <svg viewBox="-480 -280 960 560" preserveAspectRatio="none" aria-hidden="true">
          {#each placed.slice(1) as p (p.node.key)}
            <line x1="0" y1="0" x2={lx(p.x)} y2={ly(p.y)} class="edge {p.node.zone}" class:lit={hover === p.node.key} class:dim={hover !== null && hover !== p.node.key} vector-effect="non-scaling-stroke"></line>
          {/each}
        </svg>
        {#each zonesShown as z (z)}
          {@const h = zoneHead(z)}
          <span class="grp" style:left={left(h.x)} style:top={top(h.y)}>{ZONE_LABEL[z]}</span>
        {/each}
        {#each placed as p (p.node.key)}
          {@const v = ret20(p)}
          <button
            type="button"
            class="node {p.node.zone}"
            class:lit={hover === p.node.key}
            style:left={left(p.x)}
            style:top={top(p.y)}
            aria-label="{p.node.name} — {KIND[p.node.zone]} · {p.node.basis}"
            onmouseenter={() => (hover = p.node.key)}
            onmouseleave={() => (hover = null)}
            onfocus={() => (hover = p.node.key)}
            onblur={() => (hover = null)}
            onclick={() => recenter(p)}
            ondblclick={() => router.navigate(analysisPath(p.node.market, p.node.code))}
          >
            <span class="dot tone-{tone(v)}" style:width="{p.r * 2}px" style:height="{p.r * 2}px" style:margin-left="{-p.r}px"></span>
            <span class="lb">{p.node.name}</span>
            {#if v !== null}<span class="sb tone-{tone(v)}">{pct(v)}</span>{:else if p.node.market !== market}<span class="sb">{p.node.market}</span>{/if}
          </button>
        {/each}
        {#if hoverNode && hoverNode.node.zone !== 'center'}
          <div class="tip" role="tooltip">
            <b>{hoverNode.node.name}</b> <span class="mu m">{hoverNode.node.market} {hoverNode.node.code}</span>
            <div>{KIND[hoverNode.node.zone]} — {hoverNode.node.basis}{#if hoverNode.node.strength !== null} · 비중 {hoverNode.node.strength.toFixed(2)}%{/if}</div>
          </div>
        {/if}
      </div>

      <section class="side" aria-label="관계 목록">
        <h2>관계 <span class="mu">종류 · 20세션 · 출처</span></h2>
        {#if viewport.narrow}
          {#each placed.slice(1) as p (p.node.key)}
            {@const v = ret20(p)}
            <PhoneRow
              title={p.node.name}
              aside={p.node.market !== market ? `${MKT[p.node.market]} ${p.node.code}` : p.node.code}
              line={[KIND[p.node.zone], p.node.basis].filter(Boolean).join(' · ')}
              value={v === null ? null : pct(v)}
              valueTone={v === null ? null : v >= 0 ? 'up' : 'down'}
              note={v === null ? null : '20세션'}
              label="{p.node.name} — 누르면 관계 상세"
              onopen={() => (picked = p)}
            />
          {/each}
        {:else}
        {#each placed.slice(1) as p (p.node.key)}
          {@const v = ret20(p)}
          <button type="button" class="rel" class:on={hover === p.node.key} onmouseenter={() => (hover = p.node.key)} onmouseleave={() => (hover = null)} onclick={() => recenter(p)}>
            <span class="k">{KIND[p.node.zone]}</span>
            <span class="nm">{p.node.name}</span>
            <span class="m tone-{tone(v)}">{pct(v)}</span>
            <span class="s">{p.node.basis}</span>
          </button>
        {/each}
        {/if}
        {#each Object.entries(model.cut) as [z, n] (z)}<p class="mu more">{KIND[z as Zone]} {n}개 더 있음(구역 상한 12)</p>{/each}
      </section>
    </div>
  {/if}
</div>

{#if viewport.narrow}
  <Sheet open={picked !== null} onclose={() => (picked = null)} label={picked?.node.name ?? '관계'}>
    {#snippet head()}<h2 class="psh">{picked?.node.name ?? ''}</h2>{/snippet}
    {#if picked}
      {@const p = picked}
      <div class="psb">
        <FactList label="{p.node.name} 관계" facts={relFacts(p)} />
        <div class="pacts">
          <button type="button" class="pri press" onclick={() => { picked = null; router.navigate(analysisPath(p.node.market, p.node.code)); }}>종목분석 →</button>
          <button type="button" class="press" onclick={(e) => { const el = e.currentTarget; picked = null; overlays.open('drawer', { type: 'symbol', market: p.node.market, code: p.node.code }, { returnFocus: el }); }}>빠른 보기</button>
          <button type="button" class="press" onclick={() => { picked = null; recenter(p); }}>이 종목 중심으로</button>
        </div>
      </div>
    {/if}
  </Sheet>
{/if}

<style>
  .focus {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin: 0;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 500;
  }
  .sum .part {
    font-size: 14px;
    font-weight: 400;
    color: var(--ink2);
  }
  .sum b {
    font-weight: 600;
  }
  .lamp {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--pt);
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 10px 16px;
    align-items: center;
    padding: 12px 0 10px;
  }
  .search {
    position: relative;
    display: inline-flex;
    gap: 6px;
    align-items: center;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    color: var(--ink3);
  }
  .search input {
    width: 180px;
    border: 0;
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    outline: none;
  }
  .search:focus-within {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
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
    box-shadow: var(--shadow-overlay);
  }
  .hits button,
  .trail button {
    font: inherit;
    font-size: 13px;
    background: none;
    border: none;
    color: var(--ink);
    cursor: pointer;
    padding: 2px 8px;
    text-align: left;
  }
  .trail {
    display: inline-flex;
    align-items: center;
    font-size: 13px;
    color: var(--ink2);
  }
  .sep {
    color: var(--line2);
  }
  .legend {
    display: flex;
    gap: 14px;
    margin-left: auto;
    font-size: 12px;
    color: var(--ink3);
  }
  .lg {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .lg i {
    display: block;
    width: 18px;
    border-top: 1.5px solid var(--ink3);
  }
  .lg i.dash {
    border-top-style: dashed;
  }
  .lg i.dot2 {
    border-top: 2px dotted var(--ink3);
  }
  .lg i.pt {
    border-top-color: var(--pt);
  }
  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    gap: 0 24px;
    border-top: 1px solid var(--line);
  }
  .stage {
    position: relative;
    height: clamp(460px, 62vh, 640px);
    min-width: 0;
  }
  .stage svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .edge {
    stroke: var(--line2);
    stroke-width: 1;
    transition:
      stroke-width var(--dur-hover, 120ms) var(--ease, ease),
      opacity var(--dur-hover, 120ms) var(--ease, ease);
  }
  .edge.peer {
    stroke-dasharray: 5 4;
  }
  .edge.theme {
    stroke-dasharray: 1.5 4;
    stroke-linecap: round;
    stroke-width: 1.5;
  }
  .edge.cross {
    stroke: var(--pt);
  }
  .edge.near {
    stroke: var(--ink3);
  }
  .edge.lit {
    stroke: var(--ink);
    stroke-width: 2.5;
  }
  .edge.cross.lit {
    stroke: var(--pt);
  }
  .edge.dim {
    opacity: 0.45;
  }
  .grp {
    position: absolute;
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
    pointer-events: none;
  }
  .node {
    position: absolute;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--ink);
    white-space: nowrap;
    cursor: pointer;
    transform: translateY(-50%);
    z-index: 1;
  }
  .node.lit {
    z-index: 2;
  }
  .node:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 3px;
    border-radius: 4px;
  }
  .dot {
    flex: none;
    display: block;
    border-radius: 50%;
    background: var(--ink3);
    box-shadow: 0 0 0 1.5px var(--bg);
    transition: transform var(--dur-modal, 240ms) var(--ease, cubic-bezier(0.22, 1, 0.36, 1));
  }
  .node.lit .dot {
    transform: scale(1.6);
  }
  .node.center .dot {
    box-shadow:
      0 0 0 2px var(--bg),
      0 0 0 3.5px var(--ink);
  }
  .node.center .lb {
    font-size: 15px;
    font-weight: 700;
  }
  .lb {
    font-weight: 500;
    background: color-mix(in oklab, var(--bg) 82%, transparent);
  }
  .sb {
    font: 11.5px var(--f-mono);
    color: var(--ink3);
  }
  .tone-up {
    color: var(--up);
  }
  .tone-down {
    color: var(--down);
  }
  .dot.tone-up {
    background: var(--up);
  }
  .dot.tone-down {
    background: var(--down);
  }
  .dot.tone-none {
    background: var(--ink3);
  }
  .tip {
    position: absolute;
    left: 8px;
    bottom: 8px;
    max-width: 420px;
    padding: 6px 10px;
    font-size: 12px;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    color: var(--ink);
    z-index: 3;
  }
  .side {
    min-width: 0;
    padding: 10px 0;
    border-left: 1px solid var(--line);
    padding-left: 16px;
    max-height: clamp(460px, 62vh, 640px);
    overflow: auto;
  }
  .side h2 {
    margin: 0 0 6px;
    font-size: 13px;
    font-weight: 600;
  }
  .side h2 .mu {
    font-weight: 400;
    font-size: 12px;
  }
  .rel {
    display: grid;
    grid-template-columns: 64px minmax(0, 1fr) auto;
    gap: 0 8px;
    width: 100%;
    padding: 5px 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
    transition: background var(--dur-hover, 120ms) var(--ease, ease);
  }
  .rel:hover,
  .rel.on {
    background: var(--s2);
  }
  .rel .k {
    font-size: 12px;
    color: var(--ink3);
  }
  .rel .nm {
    overflow-wrap: anywhere;
  }
  .rel .s {
    grid-column: 2 / 4;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
  .more {
    margin: 6px 0 0;
    font-size: 12px;
  }
  @media (prefers-reduced-motion: reduce) {
    .dot,
    .edge,
    .rel {
      transition: opacity 150ms;
    }
    .node.lit .dot {
      transform: none;
    }
  }
  @media (max-width: 1100px) {
    .body {
      grid-template-columns: 1fr;
    }
    .side {
      border-left: 0;
      padding-left: 0;
      max-height: none;
    }
  }
  /* 폰 관계 시트(넓은 화면에서는 그려지지 않는다). */
  .psh {
    font-size: var(--fs-h2);
    font-weight: 600;
  }
  .psb {
    padding: 0 16px 24px;
  }
  .pacts {
    display: grid;
    gap: 8px;
    margin-top: 16px;
  }
  .pacts button {
    min-height: 48px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-15);
    color: var(--ink);
  }
  .pacts .pri {
    border-color: var(--ink);
    background: var(--ink);
    color: var(--bg);
    font-weight: 600;
  }
  /* 폰(2026-10-26 폰 문법): 그림 · 범례는 감추고 관계 목록만(PhoneRow) · 중심 바꾸기 칸 44px · 16px(iOS 확대 방지) · 지나온 길 단추 44px. */
  @media (max-width: 760px) {
    .focus {
      --fs-12: var(--fs-aux);
    }
    .stage {
      display: none;
    }
    .legend {
      display: none;
    }
    .search {
      flex: 1 1 100%;
      height: 44px;
    }
    .search input {
      flex: 1;
      width: auto;
      min-width: 0;
      font-size: 16px;
    }
    .hits button {
      min-height: 44px;
      font-size: var(--fs-14);
    }
    .trail {
      flex-wrap: wrap;
    }
    .trail button {
      min-height: 44px;
      font-size: var(--fs-14);
    }
    .side {
      padding-top: 4px;
    }
    .side h2 .mu {
      display: none;
    }
    .more {
      font-size: var(--fs-aux);
    }
  }
</style>
