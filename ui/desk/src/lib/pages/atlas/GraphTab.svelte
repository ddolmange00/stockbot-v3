<script lang="ts">
  /**
   * 관계망 서브탭 — plan/UI.md §5.7, 원천 = §21 `ui.relationship_graph.v1`(선택 종목 중심 2단계, 요청 한 번).
   * 1단계 = 종목이 속한 묶음(업종·세부 업종·섹터 ETF)과 연계 자산, 2단계 = 각 묶음의 다른 종목(시총 큰 순 상위 20 — 서버 규칙)과
   * 연계 종목의 업종. 선은 "같은 묶음에 속함"만 뜻하고 세기가 없다(굵기·거리로 세기를 흉내 내지 않는다).
   * 관계 유형 토글 = 그 종류를 숨김. 종목 점 클릭 = 그 종목을 중심으로, 더블클릭 = 종목분석.
   */
  import { demandTopics, desk, requestRelations } from '../../data/client.svelte';
  import type { AtlasMarket, RelationGroup, RelationshipGraphData } from '../../data/atlas';
  import { describeError, type AtlasTopicId, type RelationsOutcome } from '../../data/protocol';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import { atlasSelection } from './selection.svelte';
  import { groupLabel, mcapText, search } from './view';

  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const KIND_LABEL: Record<string, string> = { SECTOR: '같은 업종', INDUSTRY: '같은 세부 업종', SECTOR_ETF: '같은 섹터 ETF', LINKED: '연계 자산' };

  // 검색용으로 보고 있는 시장의 지도(같은 주제 — 이미 받았으면 캐시).
  const market = $derived(atlasSelection.market);
  const topicId = $derived<AtlasTopicId>(market === 'KR' ? 'atlasMapKr' : 'atlasMapUs');
  $effect(() => demandTopics('atlas-graph', [topicId]));
  const map = $derived((market === 'KR' ? desk.atlasMapKr : desk.atlasMapUs).env?.data ?? null);

  let query = $state('');
  let hidden = $state<Set<string>>(new Set());
  let result = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);
  let attempt = $state(0);

  $effect(() => {
    const code = atlasSelection.code;
    const m = atlasSelection.market;
    void attempt;
    if (code === null) {
      result = null;
      return;
    }
    const key = `${m}:${code}`;
    let live = true;
    result = { key, outcome: 'pending' };
    requestRelations({ market: m, code, depth: 2 }).then((outcome) => {
      if (live) result = { key, outcome };
    });
    return () => {
      live = false;
    };
  });

  function toggle(kind: string): void {
    const next = new Set(hidden);
    if (next.has(kind)) next.delete(kind);
    else next.add(kind);
    hidden = next;
  }

  function recenter(m: AtlasMarket, code: string): void {
    atlasSelection.pick(m, code);
  }

  function open(m: AtlasMarket, code: string): void {
    router.navigate(analysisPath(m, code));
  }

  // ── 방사형 배치(그림 좌표만 — 값이 아니다) ──
  const W = 720;
  const H = 520;
  const CX = W / 2;
  const CY = H / 2;
  const R1 = 150;
  const R2 = 90;

  interface Placed {
    key: string;
    kind: string;
    label: string;
    x: number;
    y: number;
    peers: { code: string; name: string; x: number; y: number }[];
    market: AtlasMarket | null;
    code: string | null;
  }

  function place(d: RelationshipGraphData): Placed[] {
    const items: Placed[] = [];
    const groups = d.groups.filter((g) => !hidden.has(g.kind));
    const links = hidden.has('LINKED') ? [] : d.links;
    const total = groups.length + links.length;
    let k = 0;
    const angle = () => -Math.PI / 2 + (2 * Math.PI * k++) / Math.max(total, 1);
    for (const g of groups) {
      const a = angle();
      const x = CX + R1 * Math.cos(a);
      const y = CY + R1 * Math.sin(a);
      const n = g.members.length;
      const peers = g.members.map((m, i) => {
        const spread = Math.min(Math.PI * 0.9, 0.22 * Math.max(n - 1, 1));
        const b = a + (n > 1 ? -spread / 2 + (spread * i) / (n - 1) : 0);
        return { code: m.code, name: m.name, x: x + R2 * Math.cos(b), y: y + R2 * Math.sin(b) };
      });
      items.push({ key: g.id, kind: g.kind, label: groupLabel(g), x, y, peers, market: null, code: null });
    }
    for (const l of links) {
      const a = angle();
      items.push({
        key: l.relation_id,
        kind: 'LINKED',
        label: `${l.other.name ?? l.other.code}${l.other.market ? ` · ${WORD[l.other.market]}` : ''}`,
        x: CX + R1 * Math.cos(a),
        y: CY + R1 * Math.sin(a),
        peers: [],
        market: l.other.market,
        code: l.other.code,
      });
    }
    return items;
  }

  /** 선이 원 직전에서 멈추게(§9 009 Asterism) 양끝을 줄인다. */
  function seg(x1: number, y1: number, x2: number, y2: number, r1: number, r2: number): string {
    const d = Math.hypot(x2 - x1, y2 - y1) || 1;
    const ux = (x2 - x1) / d;
    const uy = (y2 - y1) / d;
    return `M${(x1 + ux * r1).toFixed(1)} ${(y1 + uy * r1).toFixed(1)} L${(x2 - ux * r2).toFixed(1)} ${(y2 - uy * r2).toFixed(1)}`;
  }

  function groupKinds(d: RelationshipGraphData): string[] {
    const kinds = new Set(d.groups.map((g) => g.kind));
    if (d.links.length) kinds.add('LINKED');
    return [...kinds];
  }

  function peerNote(g: RelationGroup): string {
    if (!g.connects) return g.blank_reason ?? '잇지 않음';
    const shown = g.members.length;
    return g.members_truncated ? `다른 종목 ${g.peer_count.toLocaleString('ko-KR')} 중 시총 큰 ${shown}` : `다른 종목 ${g.peer_count.toLocaleString('ko-KR')}`;
  }
</script>

<div class="graph-tab">
  <label class="search">
    <span class="k">{WORD[market]} 종목 찾기</span>
    <input type="search" placeholder="이름 또는 코드" bind:value={query} autocomplete="off" />
  </label>
  {#if query.trim() && map}
    <ul class="hits">
      {#each search(map, query, 12) as i (map.nodes[i].code)}
        <li><button type="button" onclick={() => { recenter(map.market, map.nodes[i].code); query = ''; }}>{map.nodes[i].name} <span class="mono">{map.nodes[i].code}</span></button></li>
      {:else}
        <li class="muted">이 시장 명부에 없음</li>
      {/each}
    </ul>
  {/if}

  {#if atlasSelection.code === null}
    <p class="muted">시장 지도에서 종목을 고르거나 위에서 찾으면 그 종목 중심의 관계망이 그려집니다.</p>
  {:else if !result || result.outcome === 'pending'}
    <div class="sk"><SkLines lines={8} /></div>
  {:else if result.outcome.kind === 'error'}
    <ErrorState error={result.outcome.error} retryAt={null} pending={false} onretry={() => (attempt += 1)} />
    <p class="muted">{describeError(result.outcome.error)}</p>
  {:else}
    {@const d = result.outcome.env.data}
    {@const placed = place(d)}
    <!-- 요약(맨 위) -->
    <p class="lead">
      <b>{d.center.name}</b> <span class="mono">{d.center.code}</span> · {WORD[d.market]} {d.center.board} · {groupLabel(d.center.sector)}
      · 시총 {mcapText(d.center.mcap, d.center.mcap_unit) ?? '없음'} · 묶음 {d.groups.length} · 연계 {d.links.length}
    </p>
    <div class="toggles" role="group" aria-label="관계 유형">
      {#each groupKinds(d) as kind (kind)}
        <ToggleChip label={KIND_LABEL[kind] ?? kind} pressed={!hidden.has(kind)} ontoggle={() => toggle(kind)} />
      {/each}
    </div>
    <div class="grid">
      <figure class="fig">
        <svg viewBox="0 0 {W} {H}" role="img" aria-label="{d.center.name} 중심 관계망 — 옆 목록과 같은 내용">
          {#each placed as p (p.key)}
            <path class="edge" d={seg(CX, CY, p.x, p.y, 16, 10)} />
            {#each p.peers as q (q.code)}
              <path class="edge thin" d={seg(p.x, p.y, q.x, q.y, 10, 5)} />
            {/each}
          {/each}
          <circle class="center" cx={CX} cy={CY} r="14" />
          <text class="label strong" x={CX} y={CY + 32} text-anchor="middle">{d.center.name}</text>
          {#each placed as p (p.key)}
            {#if p.code && p.market}
              {@const m = p.market}
              {@const c = p.code}
              <g class="node inst" role="button" tabindex="0" aria-label="{p.label} 중심으로" onclick={() => recenter(m, c)} ondblclick={() => open(m, c)} onkeydown={(e) => e.key === 'Enter' && recenter(m, c)}>
                <circle cx={p.x} cy={p.y} r="8" />
                <text class="label" x={p.x} y={p.y - 14} text-anchor="middle">{p.label}</text>
              </g>
            {:else}
              <g class="node group">
                <rect x={p.x - 8} y={p.y - 8} width="16" height="16" rx="3" />
                <text class="label" x={p.x} y={p.y - 14} text-anchor="middle">{KIND_LABEL[p.kind] ?? p.kind} · {p.label}</text>
              </g>
            {/if}
            {#each p.peers as q (q.code)}
              <g class="node inst peer" role="button" tabindex="0" aria-label="{q.name} 중심으로" onclick={() => recenter(d.market, q.code)} ondblclick={() => open(d.market, q.code)} onkeydown={(e) => e.key === 'Enter' && recenter(d.market, q.code)}>
                <circle cx={q.x} cy={q.y} r="4" />
                <title>{q.name} {q.code}</title>
              </g>
            {/each}
          {/each}
        </svg>
        <figcaption class="muted">선 = 같은 묶음에 속함(세기 없음) · 점 클릭 = 그 종목 중심 · 더블클릭 = 종목분석</figcaption>
      </figure>

      <aside class="side" aria-label="관계 목록">
        <section>
          <p class="k">봇이 아는 것</p>
          <p use:tip={d.bot.lake.blank_reason}><Term domain="lakeCoverage" code={d.bot.lake.status} />{#if d.bot.lake.status === 'OK'}{` · ${d.bot.lake.first_date} ~ ${d.bot.lake.last_date} · ${d.bot.lake.sessions}세션`}{/if}</p>
          <p use:tip={d.bot.runtime.blank_reason}>
            러너 원천 <Term domain="runtimeSource" code={d.bot.runtime.status} />
            {#if d.bot.runtime.bound !== null} · {d.bot.runtime.bound ? '배포 종목' : '배포 종목 아님'}{/if}
            {#if d.bot.runtime.held !== null && d.bot.runtime.held > 0} · 보유 {d.bot.runtime.held}{/if}
          </p>
          {#each d.bot.runtime.candidates as c (c.candidate_id)}
            <p class="mono small">{c.strategy_id} · <Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}</p>
          {/each}
        </section>
        {#each d.groups as g (g.id)}
          {#if !hidden.has(g.kind)}
            <section>
              <p class="k"><Term domain="linkKind" code={g.kind} /> · {peerNote(g)}</p>
              <p class="gname">{groupLabel(g)}{g.as_of ? ` · 편입 기준 ${g.as_of}` : ''}</p>
              {#if g.basis}<p class="basis">근거: {g.basis}</p>{/if}
              <ul class="peers">
                {#each g.members as m (m.code)}
                  <li><button type="button" onclick={() => recenter(d.market, m.code)}>{m.name} <span class="mono">{m.code}</span> <span class="tnum dim">{mcapText(m.mcap, d.center.mcap_unit) ?? '시총 없음'}</span></button></li>
                {/each}
              </ul>
            </section>
          {/if}
        {/each}
        {#if !hidden.has('LINKED')}
          <section>
            <p class="k">연계 자산</p>
            {#each d.links as l (l.relation_id)}
              <p>
                {l.label ?? l.relation_id} · <Term domain="relationType" code={l.relation_type} /> → {l.other.name ?? l.other.code}{l.other.market ? ` (${WORD[l.other.market]})` : ''}{l.other.sector ? ` · ${groupLabel({ name: l.other.sector.name, code: l.other.sector.id, name_status: l.other.sector.name_status })}` : ''}
              </p>
              <p class="basis">확인 {l.verified_at ?? '날짜 없음'}{#if l.evidence_url} · <a href={l.evidence_url} target="_blank" rel="noopener noreferrer">근거 원문</a>{:else} · 근거 주소 없음{/if}{l.other.blank_reason ? ` · ${l.other.blank_reason}` : ''}</p>
            {:else}
              <p class="muted">{d.links_blank_reason ?? '연계 없음'}</p>
            {/each}
          </section>
        {/if}
        {#each d.link_kinds.filter((k) => k.status === 'UNSUPPORTED') as k (k.kind)}
          <p class="muted">미지원 · {WORD[d.market]} — {k.label}: {k.blank_reason ?? k.basis}</p>
        {/each}
        <section class="gaps">
          {#each d.gaps.filter((g) => g.field !== 'day_change') as g (g.field)}
            <ContractGap field={g.field === 'business_relations' ? '사업 관계' : g.field === 'market_transmission' ? '전파 강도' : g.field === 'theme_exposure' ? '테마 노출' : g.field === 'instrument_capability' ? '종목별 능력 상태' : g.field} reason={g.reason} compact />
          {/each}
        </section>
      </aside>
    </div>
  {/if}
</div>

<style>
  .graph-tab {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .search {
    display: grid;
    gap: 4px;
    max-width: 420px;
  }

  .search input {
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
  }

  .hits,
  .peers {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 2px;
  }

  .hits button,
  .peers button {
    text-align: left;
    padding: 3px 6px;
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  .hits button:hover,
  .peers button:hover {
    background: var(--s1);
  }

  .lead {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .toggles {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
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
  }

  svg {
    width: 100%;
    height: auto;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .edge {
    stroke: var(--line2);
    stroke-width: 1.2;
    fill: none;
  }

  .edge.thin {
    stroke-width: 0.8;
  }

  .center {
    fill: var(--accent);
  }

  .node circle,
  .node rect {
    fill: var(--ink3);
  }

  .node.group rect {
    fill: none;
    stroke: var(--ink2);
  }

  .node.inst {
    cursor: pointer;
  }

  .node.inst:hover circle,
  .node.inst:focus-visible circle {
    fill: var(--ink);
  }

  .label {
    font-size: 12px;
    fill: var(--ink2);
  }

  .label.strong {
    fill: var(--ink);
    font-weight: 600;
  }

  .side {
    display: grid;
    align-content: start;
    gap: var(--sp-16);
    font-size: var(--fs-14);
    min-width: 0;
  }

  .side section {
    display: grid;
    gap: 4px;
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gname {
    color: var(--ink);
    font-weight: 600;
  }

  .basis {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .muted {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .small {
    font-size: var(--fs-12);
  }

  .dim {
    color: var(--ink3);
  }

  .sk {
    padding: 8px 0;
  }

  .gaps {
    border-top: 0;
  }

  @media (max-width: 1100px) {
    .grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
