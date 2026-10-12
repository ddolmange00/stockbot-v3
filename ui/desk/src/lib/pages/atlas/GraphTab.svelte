<script lang="ts">
  /**
   * 관계망 서브탭 — plan/UI.md §5.7 · §21.2(2026-09-28 대표님 "리스트 말고 섹터 안에 종목 아이콘과 관계도").
   * 원천 = `ui.sector_graph.v1`(시장마다 한 주제 — 전 종목의 섹터 안 자리·상대강도·비중·배치를 서버가 한 번에 계산).
   * 캔버스 한 장에 섹터 블록(국장 묶음 · 미장 묶음) → 분야 원 → 종목 원(로고/이니셜). **클릭 = 선택**(카드) — 카메라는
   * [전체]·[선택으로]·[그림에서 보기]·검색만 옮긴다. 색·자리·표식은 서버 값의 표현이다.
   */
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AtlasMarket, SectorGraphData } from '../../data/atlas';
  import type { AtlasTopicId } from '../../data/protocol';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import { buildWorld, findNodes, type ColorBasis, type Scope } from './constellation';
  import { pctText, TONE_LEGEND, tone } from './graph';
  import GraphView from './GraphView.svelte';
  import RunnerSectors from './RunnerSectors.svelte';
  import { viewport } from './narrow.svelte';
  import { atlasSelection } from './selection.svelte';

  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const SCOPES: { id: Scope; label: string }[] = [
    { id: 'both', label: '국장·미장 함께' },
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ];
  const BASES: { id: ColorBasis; label: string }[] = [
    { id: 'sector', label: '섹터 대비' },
    { id: 'field', label: '분야 대비' },
  ];

  const scope = $derived(atlasSelection.scope);
  const window = $derived(atlasSelection.window);
  const basis = $derived(atlasSelection.basis);
  const topics = $derived<AtlasTopicId[]>(scope === 'KR' ? ['atlasGraphKr'] : scope === 'US' ? ['atlasGraphUs'] : ['atlasGraphKr', 'atlasGraphUs']);
  $effect(() => demandTopics('atlas-graph', topics));

  const krState = $derived(desk.atlasGraphKr);
  const usState = $derived(desk.atlasGraphUs);
  const kr = $derived<SectorGraphData | null>(scope === 'US' ? null : (krState.env?.data ?? null));
  const us = $derived<SectorGraphData | null>(scope === 'KR' ? null : (usState.env?.data ?? null));
  // 보이는 시장마다 러너 섹터 단면(세대 17) — 서버 값 그대로.
  const runnerBlocks = $derived([kr, us].flatMap((d) => (d?.rs_runner ? [d.rs_runner] : [])));
  const waiting = $derived((scope !== 'US' && !kr) || (scope !== 'KR' && !us));
  const failed = $derived(scope !== 'US' && !kr && krState.kind === 'error' ? krState : scope !== 'KR' && !us && usState.kind === 'error' ? usState : null);
  const world = $derived(buildWorld(kr, us, scope, viewport.aspect));

  let query = $state('');
  const hits = $derived(query.trim() ? findNodes(world, query, 12) : []);

  function open(market: AtlasMarket, code: string): void {
    router.navigate(analysisPath(market, code));
  }

  function quick(market: AtlasMarket, code: string, el: HTMLElement): void {
    overlays.open('drawer', { type: 'symbol', market, code }, { returnFocus: el });
  }

  /** 시장 요약 한 줄 — 서버 값만(섹터 순위 1·마지막 = 서버 `rank`). */
  function summary(doc: SectorGraphData) {
    const w = doc.windows.find((x) => x.window === window) ?? null;
    const ranked = doc.sectors.map((s) => ({ s, g: s.rs.find((r) => r.window === window) ?? null })).filter((x) => x.g?.rank !== null && x.g?.rank !== undefined);
    const best = ranked.find((x) => x.g?.rank === 1) ?? null;
    const worst = ranked.find((x) => x.g !== null && x.g.rank === x.g.of && (x.g.of ?? 0) > 1) ?? null;
    const marked = doc.rows.filter((r) => (r.marks?.[window === 60 ? 1 : 0] ?? 0) !== 0).length;
    return { w, best, worst, marked };
  }

  const sectorOrder = $derived.by(() => {
    const d = kr ?? us;
    return d ? d.sectors.map((s) => s.id) : [];
  });

  function sectorChip(id: string, doc: SectorGraphData | null) {
    const s = doc?.sectors.find((x) => x.id === id);
    return s ? { name: s.name, g: s.rs.find((r) => r.window === window) ?? null, count: s.count } : null;
  }

  const sameIssuer = $derived(world.nodeEdges.filter((e) => e.kind === 'SAME_ISSUER').length);
  const kinds = $derived((kr ?? us)?.edge_kinds ?? []);
</script>

<div class="graph-tab">
  {#if waiting && failed}
    <ErrorState error={failed.error} retryAt={failed.retryAt} pending={false} />
  {:else if waiting}
    <div class="sk"><SkLines lines={8} /></div>
  {:else}
    <!-- 요약(맨 위): 시장별 기준일 · 기준 종목 · 가장 강한/약한 섹터 · 규모 -->
    <div class="lead">
      {#each [kr, us].filter((d): d is SectorGraphData => d !== null) as doc (doc.market)}
        {@const s = summary(doc)}
          <p>
            <b>{WORD[doc.market]}</b>
            <span class="dim">기준일 {doc.as_of ?? reasonText(doc.status === 'READY' ? null : doc.blank_reason, doc.status === 'READY' ? null : doc.status)}</span>
            · {doc.benchmark?.name ?? doc.benchmark?.instrument_id ?? '시장'} {window}세션 <span class="tnum tone-{tone(s.w?.market_return_pct ?? null)}" use:tip={s.w?.blank_reason ?? null}>{pctText(s.w?.market_return_pct ?? null) ?? '—'}</span>
            {#if s.best?.g}· 강한 섹터 {s.best.s.name} <span class="tnum tone-{tone(s.best.g.vs_market_pct)}">{pctText(s.best.g.vs_market_pct, '%p') ?? '—'}</span>{/if}
            {#if s.worst?.g}· 약한 섹터 {s.worst.s.name} <span class="tnum tone-{tone(s.worst.g.vs_market_pct)}">{pctText(s.worst.g.vs_market_pct, '%p') ?? '—'}</span>{/if}
            <span class="dim">· 분야 {doc.counts.fields} · 종목 {doc.counts.in_fields.toLocaleString('ko-KR')}{doc.counts.unassigned ? ` (분류 없음 ${doc.counts.unassigned.toLocaleString('ko-KR')} 제외)` : ''} · 섹터 안 선도·후행 {s.marked.toLocaleString('ko-KR')}</span>
          </p>
      {/each}
    </div>

    <div class="controls">
      <div class="seg" role="group" aria-label="시장 범위">
        {#each SCOPES as s (s.id)}
          <button type="button" aria-pressed={scope === s.id} onclick={() => (atlasSelection.scope = s.id)}>{s.label}</button>
        {/each}
      </div>
      <div class="seg" role="group" aria-label="상대강도 창">
        {#each [20, 60] as w (w)}
          <button type="button" aria-pressed={window === w} onclick={() => (atlasSelection.window = w)}>{w}세션</button>
        {/each}
      </div>
      <div class="seg" role="group" aria-label="색 기준">
        {#each BASES as b (b.id)}
          <button type="button" aria-pressed={basis === b.id} onclick={() => (atlasSelection.basis = b.id)}>{b.label}</button>
        {/each}
      </div>
      <button type="button" class="toggle" aria-pressed={atlasSelection.showSpans} onclick={() => (atlasSelection.showSpans = !atlasSelection.showSpans)}>여러 섹터 걸친 종목 선</button>
      <label class="search">
        <span class="sr">종목 찾기</span>
        <input type="search" placeholder="종목 찾기(이름·코드, 두 시장)" bind:value={query} autocomplete="off" />
      </label>
    </div>
    {#if (kr ?? us)?.rs_desk}<p class="rs-runner">상대강도 — {(kr ?? us)?.rs_desk}</p>{/if}
    {#each runnerBlocks as b (b.market ?? b.text)}<RunnerSectors block={b} />{/each}
    {#if hits.length || query.trim()}
      <ul class="hits">
        {#each hits as i (i)}
          {@const n = world.nodes[i]}
          <li>
            <button type="button" onclick={() => { atlasSelection.lookAt({ kind: 'node', market: n.market, code: n.row.code }); query = ''; }}>
              {n.row.name} <span class="mono">{n.row.code}</span> <span class="dim">{WORD[n.market]} · {world.fields[n.field].name}</span>
            </button>
          </li>
        {:else}
          <li class="muted">그림에 없음(분류 없는 종목·다른 시장 범위)</li>
        {/each}
      </ul>
    {/if}

    <!-- 섹터 띠: 선언 순서, 시장별 섹터 vs 시장(서버 값). 누르면 선택(카드), 두 번 누르면 그 섹터로 이동. -->
    <div class="strip" role="group" aria-label="섹터">
      {#each sectorOrder as id (id)}
        {@const a = scope !== 'US' ? sectorChip(id, kr) : null}
        {@const b = scope !== 'KR' ? sectorChip(id, us) : null}
        {@const name = a?.name ?? b?.name ?? id}
        <button
          type="button"
          class="chip"
          class:sel={atlasSelection.sel?.kind === 'block' && atlasSelection.sel.sector === id}
          onclick={() => (atlasSelection.sel = atlasSelection.sel?.kind === 'block' && atlasSelection.sel.sector === id ? null : { kind: 'block', sector: id })}
          ondblclick={() => atlasSelection.lookAt({ kind: 'block', sector: id })}
        >
          <span class="name">{name}</span>
          {#if a}<span class="v tone-{tone(a.g?.vs_market_pct ?? null)}" use:tip={a.g?.blank_reason ?? null}>국 {pctText(a.g?.vs_market_pct ?? null, '%p') ?? '—'}</span>{/if}
          {#if b}<span class="v tone-{tone(b.g?.vs_market_pct ?? null)}" use:tip={b.g?.blank_reason ?? null}>미 {pctText(b.g?.vs_market_pct ?? null, '%p') ?? '—'}</span>{/if}
        </button>
      {/each}
    </div>

    <GraphView
      {world}
      fitKey={scope}
      {window}
      {basis}
      showSpans={atlasSelection.showSpans}
      bind:selected={atlasSelection.sel}
      focus={atlasSelection.focus}
      label="관계망 — 섹터 안 분야와 종목, 국장·미장 대응"
      onopen={open}
      onquick={quick}
    />

    <div class="legend" aria-label="범례">
      <span>크기 = 시총(시장별 척도)</span>
      <span>색 = {basis === 'field' ? '분야' : '섹터'} 대비 {window}세션</span>
      {#each TONE_LEGEND as t (t.tone)}
        <span class="sw"><i class="dot tone-{t.tone}"></i>{t.label}</span>
      {/each}
      <span class="sw"><i class="line dashed"></i>국장↔미장 대응 분야(<Term domain="reviewState" code={(kr ?? us)?.taxonomy_review ?? null} />)</span>
      <span class="sw"><i class="line"></i>동일 발행사 {sameIssuer}쌍</span>
      <span class="sw"><i class="ring"></i>다른 섹터에도 걸침</span>
      <span class="sw">▲▼ 섹터 안 상위·하위 10%</span>
    </div>
    <p class="muted kinds">
      선은 관계가 있다는 뜻뿐 — 굵기·거리는 세기가 아닙니다.
      {#each kinds.filter((k) => k.markets.every((m) => m.status === 'NO_PRODUCER')) as k, i (k.kind)}{i === 0 ? ' 아직 없는 관계: ' : ' · '}<Term domain="edgeKind" code={k.kind} />{/each}
      {#if (kr ?? us)?.logos.status === 'MISSING'} · 로고 저장소 없음 — 이름 첫 글자로 표시{/if}
    </p>
  {/if}
</div>

<style>
  .graph-tab {
    display: grid;
    gap: var(--sp-12, 12px);
    min-width: 0;
  }

  .lead {
    display: grid;
    gap: 2px;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 12px;
    align-items: center;
  }

  /* 상대강도가 러너에게 무엇인지 — 서버 문장 그대로(rs_runner). */
  .rs-runner {
    margin: 2px 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .seg {
    display: inline-flex;
    gap: 2px;
  }

  .seg button,
  .toggle {
    min-height: 32px;
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .seg button[aria-pressed='true'],
  .toggle[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
    font-weight: 600;
  }

  .search {
    flex: 1 1 200px;
    min-width: 0;
    max-width: 320px;
  }

  .search input {
    width: 100%;
    height: 34px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }

  .hits {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 2px;
  }

  .hits button {
    text-align: left;
    min-height: 32px;
    padding: 3px 6px;
    border-radius: var(--r-chip);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .hits button:hover {
    background: var(--s1);
  }

  .strip {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    display: inline-flex;
    gap: 6px;
    align-items: baseline;
    min-height: 32px;
    padding: 4px 10px;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .chip.sel {
    border-color: var(--line2);
    color: var(--ink);
    font-weight: 600;
    color: var(--ink);
  }

  .chip .name {
    font-weight: 600;
  }

  .chip .v {
    font-size: var(--fs-12);
    font-variant-numeric: tabular-nums;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 12px;
    font-size: var(--fs-12);
    color: var(--ink2);
    align-items: center;
  }

  .sw {
    display: inline-flex;
    gap: 4px;
    align-items: center;
  }

  .dot {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }

  .dot.tone-up3 {
    background: var(--up);
  }

  .dot.tone-up2 {
    background: color-mix(in srgb, var(--up) 60%, transparent);
  }

  .dot.tone-up1 {
    background: color-mix(in srgb, var(--up) 30%, transparent);
  }

  .dot.tone-down1 {
    background: color-mix(in srgb, var(--down) 30%, transparent);
  }

  .dot.tone-down2 {
    background: color-mix(in srgb, var(--down) 60%, transparent);
  }

  .dot.tone-down3 {
    background: var(--down);
  }

  .dot.tone-none {
    background: var(--line2);
  }

  .line {
    display: inline-block;
    width: 18px;
    border-top: 1px solid var(--ink2);
  }

  .line.dashed {
    border-top-style: dashed;
    border-top-color: var(--ink3);
  }

  .ring {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    border: 1px dashed var(--ink2);
  }

  .kinds {
    margin-top: -4px;
  }

  .muted {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .tnum {
    font-variant-numeric: tabular-nums;
  }

  .tone-up3,
  .tone-up2 {
    color: var(--up);
  }

  .tone-down3,
  .tone-down2 {
    color: var(--down);
  }

  .sk {
    padding: 8px 0;
  }

  @media (pointer: coarse), (max-width: 760px) {
    .seg button,
    .toggle,
    .chip,
    .hits button {
      min-height: 40px;
    }

    .search input {
      height: 40px;
    }

    /* 폰: 섹터 띠는 그림 아래 두 칸 격자(이름 한 줄 · 값 한 줄) — 첫 화면에 그림이 보이게. */
    .strip {
      order: 10;
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 4px;
    }

    .chip {
      display: grid;
      grid-template-columns: auto auto;
      justify-content: start;
      gap: 0 6px;
      padding: 4px 8px;
    }

    .chip .name {
      grid-column: 1 / -1;
      font-size: var(--fs-13);
    }

    .lead p {
      font-size: var(--fs-13);
    }

    .legend,
    .kinds {
      order: 11;
    }

    .search {
      max-width: none;
      flex-basis: 100%;
    }
  }
</style>
