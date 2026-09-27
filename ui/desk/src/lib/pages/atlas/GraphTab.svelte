<script lang="ts">
  /**
   * 관계망 서브탭 — plan/UI.md §5.7 · §21.1(2026-09-27 대표님 피드백으로 교체).
   * 섹터 → 분야 → 종목 계층을 국장·미장 한 그래프로: 원천 = `ui.sector_tree.v1`(주제, 양 시장 한 문서) + 종목 중심일 때
   * `ui.relationship_graph.v1` 2단계 한 번 + 옆 패널의 1단계·분야 구성 한 쪽(요청 때).
   * **노드 클릭 = 선택**(옆 패널에 정보 + 닿는 선만 강조) — 중심은 그대로. [중심으로]·검색·지도의 [관계망에서 보기]만 중심을 옮긴다.
   * 색은 서버 상대강도 값의 표현(범례 기준 = graph.ts `TONE_CUTS`), 선은 서버가 선언한 관계 종류뿐.
   */
  import { demandTopics, desk, requestRelations } from '../../data/client.svelte';
  import type { AtlasMarket, SectorTreeData } from '../../data/atlas';
  import { describeError, type AtlasTopicId, type RelationsOutcome } from '../../data/protocol';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import GraphCanvas from './GraphCanvas.svelte';
  import NodePanel from './NodePanel.svelte';
  import { atlasSelection } from './selection.svelte';
  import { focusNode, instrumentGraph, pctText, rsAt, sectorGraph, sectorNode, TONE_LEGEND, tone, type Focus, type GNode, type Scope } from './graph';
  import { search } from './view';

  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const SCOPES: { id: Scope; label: string }[] = [
    { id: 'both', label: '국장·미장 함께' },
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ];

  // 섹터 계층(양 시장 한 문서) + 검색용으로 보고 있는 시장의 지도(이미 받았으면 캐시).
  const mapTopic = $derived<AtlasTopicId>(atlasSelection.market === 'KR' ? 'atlasMapKr' : 'atlasMapUs');
  $effect(() => demandTopics('atlas-graph', ['atlasSectors', mapTopic]));
  const treeState = $derived(desk.atlasSectors);
  const tree = $derived<SectorTreeData | null>(treeState.env?.data ?? null);
  const map = $derived((atlasSelection.market === 'KR' ? desk.atlasMapKr : desk.atlasMapUs).env?.data ?? null);

  const view = $derived(atlasSelection.graph);
  const window = $derived(atlasSelection.window);
  const scope = $derived(atlasSelection.scope);
  /** 중심이 없으면 선언 순서 첫 섹터(서버 순서 — 순위가 아니다). */
  const focus = $derived<Focus | null>(view.focus ?? (tree && tree.sectors.length ? { kind: 'sector', id: tree.sectors[0].id } : null));

  // 종목 중심 = relations 2단계 한 번.
  let relResult = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);
  let attempt = $state(0);
  $effect(() => {
    const f = focus;
    void attempt;
    if (!f || f.kind !== 'instrument') {
      relResult = null;
      return;
    }
    const key = `${f.market}:${f.code}`;
    let live = true;
    relResult = { key, outcome: 'pending' };
    requestRelations({ market: f.market, code: f.code, depth: 2 }).then((outcome) => {
      if (live) relResult = { key, outcome };
    });
    return () => {
      live = false;
    };
  });
  const focusRel = $derived(relResult && relResult.outcome !== 'pending' && relResult.outcome.kind === 'ready' ? relResult.outcome.env.data : null);

  const graph = $derived.by(() => {
    if (!focus) return null;
    if (focus.kind === 'sector') return tree ? sectorGraph(tree, focus.id, scope, window) : null;
    return focusRel ? instrumentGraph(focusRel, window, tree) : null;
  });
  const selected = $derived(view.selected);

  let query = $state('');

  function centerOn(f: Focus): void {
    atlasSelection.centerOn(f);
  }

  function open(market: AtlasMarket, code: string): void {
    router.navigate(analysisPath(market, code));
  }

  function openNode(n: GNode): void {
    if (n.kind === 'instrument' && n.market && n.code) open(n.market, n.code);
  }

  function quick(market: AtlasMarket, code: string, el: HTMLElement): void {
    overlays.open('drawer', { type: 'symbol', market, code }, { returnFocus: el });
  }

  function keydown(e: KeyboardEvent): void {
    if (e.key === 'Escape' && selected !== null) atlasSelection.selectNode(null);
  }

  function sectorRs(s: SectorTreeData['sectors'][number], market: AtlasMarket) {
    const part = s.markets.find((m) => m.market === market);
    return part ? { part, rs: rsAt(part.rs, window) } : null;
  }

  const focusLabel = $derived.by(() => {
    if (!focus) return '';
    if (focus.kind === 'sector') return `${tree?.sectors.find((s) => s.id === focus.id)?.name ?? focus.id} 섹터 계층`;
    return `${focusRel?.center.name ?? focus.code} 중심`;
  });
</script>

<svelte:window onkeydown={keydown} />

<div class="graph-tab">
  {#if !tree}
    {#if treeState.kind === 'error'}
      <ErrorState error={treeState.error} retryAt={treeState.retryAt} pending={false} />
    {:else}
      <div class="sk"><SkLines lines={8} /></div>
    {/if}
  {:else}
    <!-- 요약(맨 위) -->
    <div class="lead">
      <p>
        선언 매핑 {tree.taxonomy.version ?? '—'} · <Term domain="reviewState" code={tree.taxonomy.review?.state ?? null} empty="매핑 없음" />
        {#if tree.taxonomy.blank_reason}<span class="muted"> — {tree.taxonomy.blank_reason}</span>{/if}
      </p>
      {#each tree.markets as m (m.market)}
        {@const w = rsAt(m.windows, window)}
        <p class="dim" use:tip={m.benchmark.blank_reason ?? w?.blank_reason ?? null}>
          {WORD[m.market]} · 기준일 {m.as_of ?? '없음'} · 시장 = {m.benchmark.name ?? m.benchmark.instrument_id ?? '없음'} {window}세션 <span class="tnum">{pctText(w?.market_return_pct ?? null) ?? '—'}</span>
          · 분야 소속 {m.counts.in_fields.toLocaleString('ko-KR')} / {m.counts.instruments.toLocaleString('ko-KR')}종목 · 기준일 종가 {m.counts.with_bars.toLocaleString('ko-KR')}
          · 분류 없음 {m.counts.unassigned.toLocaleString('ko-KR')}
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
        {#each tree.windows as w (w)}
          <button type="button" aria-pressed={window === w} onclick={() => (atlasSelection.window = w)}>{w}세션</button>
        {/each}
      </div>
      <label class="search">
        <span class="k">{WORD[atlasSelection.market]} 종목 찾기</span>
        <input type="search" placeholder="이름 또는 코드" bind:value={query} autocomplete="off" />
      </label>
      <div class="seg" role="group" aria-label="찾기 시장">
        {#each ['KR', 'US'] as const as m (m)}
          <button type="button" aria-pressed={atlasSelection.market === m} onclick={() => (atlasSelection.market = m)}>{WORD[m]}</button>
        {/each}
      </div>
    </div>
    {#if query.trim() && map}
      <ul class="hits">
        {#each search(map, query, 12) as i (map.nodes[i].code)}
          <li><button type="button" onclick={() => { centerOn({ kind: 'instrument', market: map.market, code: map.nodes[i].code }); query = ''; }}>{map.nodes[i].name} <span class="mono">{map.nodes[i].code}</span></button></li>
        {:else}
          <li class="muted">이 시장 명부에 없음</li>
        {/each}
      </ul>
    {/if}

    <!-- 섹터 띠: 선언 순서, 시장별 섹터 vs 시장 -->
    <div class="strip" role="group" aria-label="섹터">
      {#each tree.sectors as s (s.id)}
        {@const kr = sectorRs(s, 'KR')}
        {@const us = sectorRs(s, 'US')}
        <button
          type="button"
          class="chip"
          class:on={focus?.kind === 'sector' && focus.id === s.id}
          class:sel={selected === sectorNode(s.id)}
          onclick={() => atlasSelection.selectNode(sectorNode(s.id))}
          ondblclick={() => centerOn({ kind: 'sector', id: s.id })}
        >
          <span class="name">{s.name}</span>
          {#if scope !== 'US'}<span class="v tone-{tone(kr?.rs?.vs_market_pct ?? null)}" use:tip={kr?.rs?.blank_reason ?? null}>국 {pctText(kr?.rs?.vs_market_pct ?? null, '%p') ?? '—'}</span>{/if}
          {#if scope !== 'KR'}<span class="v tone-{tone(us?.rs?.vs_market_pct ?? null)}" use:tip={us?.rs?.blank_reason ?? null}>미 {pctText(us?.rs?.vs_market_pct ?? null, '%p') ?? '—'}</span>{/if}
        </button>
      {/each}
    </div>
    {#if tree.sectors_blank_reason}<p class="muted">{tree.sectors_blank_reason}</p>{/if}

    <div class="grid">
      <figure class="fig">
        <figcaption class="cap">
          <b>{focusLabel}</b>
          {#if focus?.kind === 'instrument' && focusRel?.path.sector}
            {@const sid = focusRel.path.sector.id}
            · <button type="button" class="link" onclick={() => centerOn({ kind: 'sector', id: sid })}>{focusRel.path.sector.name} 섹터 계층으로</button>
          {/if}
        </figcaption>
        {#if focus?.kind === 'instrument' && relResult && relResult.outcome !== 'pending' && relResult.outcome.kind === 'error'}
          <ErrorState error={relResult.outcome.error} retryAt={null} pending={false} onretry={() => (attempt += 1)} />
          <p class="muted">{describeError(relResult.outcome.error)}</p>
        {:else if !graph}
          <div class="sk"><SkLines lines={8} /></div>
        {:else}
          <!-- 중심 노드 자체의 선택은 강조하지 않는다(그림 전체가 그 노드의 관계라서) — 다른 노드를 고를 때만 흐림. -->
          <GraphCanvas
            {graph}
            selected={focus && selected === focusNode(focus) ? null : selected}
            label="{focusLabel} — 옆 패널과 같은 내용"
            onselect={(id) => atlasSelection.selectNode(id)}
            onopen={openNode}
          />
          <div class="legend" aria-label="색 범례">
            <span class="k">색 = {focus?.kind === 'sector' ? '분야 vs 섹터 · 종목 vs 분야' : '분야 vs 섹터 · 종목 vs 분야 · 섹터 vs 시장'}({window}세션, 서버 값)</span>
            {#each TONE_LEGEND as t (t.tone)}
              <span class="sw"><i class="dot tone-{t.tone}"></i>{t.label}</span>
            {/each}
            <span class="sw"><i class="line dashed"></i>대응 분야 · 섹터 ETF(점선)</span>
          </div>
          <p class="muted">점을 누르면 옆에 정보가 나옵니다(중심은 그대로) · [중심으로]로만 중심이 바뀝니다 · 종목 더블클릭 = 종목분석 · Esc = 선택 해제. 선은 관계가 있다는 뜻뿐, 굵기·거리는 세기가 아닙니다.</p>
          {#if graph.hidden.fields.length}
            <details class="more">
              <summary>그림에 싣지 않은 분야 {graph.hidden.fields.length}개(시총 합 순)</summary>
              <ul class="plain">
                {#each graph.hidden.fields as f (f.id)}
                  {@const r = rsAt(f.rs, window)}
                  <li><button type="button" class="link" onclick={() => atlasSelection.selectNode(`F:${f.id}`)}>{f.name}</button> <span class="dim">{WORD[f.market]} · {f.count}종목 · vs 섹터 {pctText(r?.vs_sector_pct ?? null, '%p') ?? '—'}</span></li>
                {/each}
              </ul>
            </details>
          {/if}
          {#if graph.hidden.externalEdges.length}
            <details class="more">
              <summary>다른 섹터의 대응 분야 {graph.hidden.externalEdges.length}개</summary>
              <ul class="plain">
                {#each graph.hidden.externalEdges as e (e.field + e.other)}
                  {@const other = tree.fields.find((f) => f.id === e.other)}
                  <li>{tree.fields.find((f) => f.id === e.field)?.name ?? e.field} ↔ <button type="button" class="link" onclick={() => atlasSelection.selectNode(`F:${e.other}`)}>{other?.name ?? e.other}</button> <span class="dim">({other?.sector ? (tree.sectors.find((s) => s.id === other.sector)?.name ?? other.sector) : '섹터 없음'}) — {e.basis}</span></li>
                {/each}
              </ul>
            </details>
          {/if}
        {/if}
      </figure>

      <NodePanel
        {tree}
        {graph}
        {selected}
        {focusRel}
        {window}
        oncenter={centerOn}
        onselect={(id) => atlasSelection.selectNode(id)}
        onopen={open}
        onquick={quick}
      />
    </div>

    <section class="kinds">
      <p class="k">관계선 종류와 출처(서버 선언)</p>
      <ul class="plain">
        {#each tree.edge_kinds as k (k.kind)}
          <li>
            <Term domain="edgeKind" code={k.kind} /> — {k.source}
            {#each k.markets as m (m.market)}
              <span class="dim" use:tip={m.blank_reason}> · {WORD[m.market]} <Term domain="edgeStatus" code={m.status} /></span>
            {/each}
          </li>
        {/each}
      </ul>
      {#if tree.defects.length}
        <p class="muted">선언 매핑 중 명부에 없는 분야 {tree.defects.length}개: {tree.defects.map((d) => d.key).join(' · ')}</p>
      {/if}
      {#each tree.gaps.filter((g) => g.field === 'business_relations' || g.field === 'theme_exposure') as g (g.field)}
        <ContractGap field={g.field === 'business_relations' ? '사업 관계' : '테마 노출'} reason={g.reason} compact />
      {/each}
    </section>

    <details class="more">
      <summary>봇 능력 SECTOR_RS.MAP(21세션, 러너 바인딩 전)</summary>
      {#each tree.markets as m (m.market)}
        {@const srm = m.sector_rs_map}
        <p class="k">{WORD[m.market]} · 축 {srm.axis} · 기준일 {srm.as_of ?? '없음'} · 시작 {srm.base_date ?? '—'} · 종목 {srm.members} · <span use:tip={srm.runtime_binding_reason}>{srm.runtime_binding === 'NOT_BOUND' ? '러너 미연결' : srm.runtime_binding}</span></p>
        {#if srm.rows.length === 0}
          <p class="muted">{srm.blank_reason ?? '행 없음'}</p>
        {:else}
          <table class="srm">
            <thead><tr><th>순위</th><th>업종</th><th>수익률</th><th>vs 시장</th><th>종목</th><th>표식</th></tr></thead>
            <tbody>
              {#each srm.rows as r (r.sector)}
                <tr>
                  <td class="tnum">{r.rank}/{r.n_sectors}</td>
                  <td>{r.name ?? r.sector}</td>
                  <td class="tnum">{pctText(r.cap_weighted_return_pct) ?? '—'}</td>
                  <td class="tnum tone-{tone(r.rs_pct)}">{pctText(r.rs_pct, '%p') ?? '—'}</td>
                  <td class="tnum">{r.member_count}</td>
                  <td>{r.is_leading ? '선도' : r.is_lagging ? '부진' : ''}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      {/each}
    </details>
  {/if}
</div>

<style>
  .graph-tab {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .lead {
    display: grid;
    gap: 2px;
    font-size: var(--fs-14);
  }

  .lead p:first-child {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    align-items: end;
  }

  .seg {
    display: inline-flex;
    gap: 2px;
  }

  .seg button {
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .seg button[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
    font-weight: 600;
  }

  .search {
    display: grid;
    gap: 4px;
    min-width: 220px;
  }

  .search input {
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
  }

  .hits,
  .plain {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 2px;
  }

  .hits button {
    text-align: left;
    padding: 3px 6px;
    border-radius: var(--r-chip);
    color: var(--ink);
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
    padding: 4px 10px;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .chip.on {
    border-color: var(--ink2);
    color: var(--ink);
  }

  .chip.sel {
    border-color: var(--accent);
  }

  .chip .name {
    font-weight: 600;
  }

  .chip .v {
    font-size: var(--fs-12);
    font-variant-numeric: tabular-nums;
  }

  .grid {
    display: grid;
    grid-template-columns: minmax(0, 8fr) minmax(0, 4fr);
    gap: var(--sp-16);
  }

  .fig {
    margin: 0;
    display: grid;
    gap: 6px;
    align-content: start;
    min-width: 0;
  }

  .cap {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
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
    background: var(--ink3);
  }

  .dot.tone-up3 {
    background: var(--up);
  }

  .dot.tone-up2 {
    background: color-mix(in srgb, var(--up) 65%, transparent);
  }

  .dot.tone-up1 {
    background: color-mix(in srgb, var(--up) 30%, transparent);
  }

  .dot.tone-down1 {
    background: color-mix(in srgb, var(--down) 30%, transparent);
  }

  .dot.tone-down2 {
    background: color-mix(in srgb, var(--down) 65%, transparent);
  }

  .dot.tone-down3 {
    background: var(--down);
  }

  .dot.tone-none {
    background: none;
    border: 1px dashed var(--ink3);
  }

  .line.dashed {
    display: inline-block;
    width: 18px;
    border-top: 1px dashed var(--ink3);
  }

  .tone-up3,
  .tone-up2 {
    color: var(--up);
  }

  .tone-down3,
  .tone-down2 {
    color: var(--down);
  }

  .kinds {
    display: grid;
    gap: 4px;
    font-size: var(--fs-13);
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }

  .more summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .srm {
    border-collapse: collapse;
    font-size: var(--fs-13);
    margin: 4px 0 10px;
  }

  .srm th,
  .srm td {
    padding: 2px 8px;
    border-bottom: 1px solid var(--line);
    text-align: right;
  }

  .srm th:nth-child(2),
  .srm td:nth-child(2),
  .srm td:last-child {
    text-align: left;
  }

  .link {
    color: var(--ink);
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 2px;
    padding: 0;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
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

  .sk {
    padding: 8px 0;
  }

  @media (max-width: 1100px) {
    .grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
