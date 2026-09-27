<script lang="ts">
  /**
   * 관계망 옆 패널(§21.1) — 선택한 노드의 정보. 캔버스의 중심은 바꾸지 않는다([중심으로]만 옮긴다).
   * 종목 = 섹터 경로 · 소속(여러 섹터에 걸침) · 관계선(종류·출처) · 상대강도(서버 값) · 봇이 아는 것 — `relations?depth=1` 한 번.
   * 분야 = 섹터 · 원천 분류 · 구성 수 · 상대강도 · 대응 분야 · 구성 종목 표(`ui.field_members.v1`, 30행씩).
   * 섹터 = 시장별 상대강도 · 분야 목록. 값이 없으면 서버 사유를 그대로.
   */
  import { requestField, requestRelations } from '../../data/client.svelte';
  import type {
    AtlasMarket,
    FieldMembersData,
    RelationshipGraphData,
    SectorTreeData,
    TreeField,
  } from '../../data/atlas';
  import { describeError, type FieldOutcome, type RelationsOutcome } from '../../data/protocol';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Term from '../../widgets/Term.svelte';
  import { fieldNode, neighbours, parseInstNode, pctText, rsAt, tone, type Focus, type Graph } from './graph';
  import { mcapText } from './view';

  let {
    tree,
    graph,
    selected,
    focusRel,
    window,
    oncenter,
    onselect,
    onopen,
    onquick,
  }: {
    tree: SectorTreeData | null;
    graph: Graph | null;
    selected: string | null;
    /** 중심 종목의 2단계 응답(펀드·연계 노드 정보의 원천). */
    focusRel: RelationshipGraphData | null;
    window: number;
    oncenter: (focus: Focus) => void;
    onselect: (id: string | null) => void;
    onopen: (market: AtlasMarket, code: string) => void;
    onquick: (market: AtlasMarket, code: string, el: HTMLElement) => void;
  } = $props();

  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const kind = $derived(selected?.slice(0, 1) ?? null);
  const inst = $derived(selected ? parseInstNode(selected) : null);

  // ── 종목: relations 1단계 한 번(중심 종목이면 이미 받은 2단계 응답) ──
  let relState = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);
  $effect(() => {
    const i = inst;
    if (!i) {
      relState = null;
      return;
    }
    const key = `${i.market}:${i.code}`;
    if (focusRel && focusRel.market === i.market && focusRel.center.code === i.code) {
      relState = null;
      return;
    }
    let live = true;
    relState = { key, outcome: 'pending' };
    requestRelations({ market: i.market, code: i.code, depth: 1 }).then((outcome) => {
      if (live) relState = { key, outcome };
    });
    return () => {
      live = false;
    };
  });
  const rel = $derived.by((): RelationshipGraphData | null => {
    if (!inst) return null;
    if (focusRel && focusRel.market === inst.market && focusRel.center.code === inst.code) return focusRel;
    return relState && relState.outcome !== 'pending' && relState.outcome.kind === 'ready' ? relState.outcome.env.data : null;
  });

  // ── 분야: 구성 종목 한 쪽 ──
  const field = $derived.by((): TreeField | null => {
    if (kind !== 'F' || !selected || !tree) return null;
    const id = selected.slice(2);
    return tree.fields.find((f) => f.id === id) ?? null;
  });
  let pageOffset = $state(0);
  let pageState = $state<{ key: string; outcome: FieldOutcome | 'pending' } | null>(null);
  $effect(() => {
    void selected;
    pageOffset = 0;
  });
  $effect(() => {
    const f = field;
    const offset = pageOffset;
    if (!f) {
      pageState = null;
      return;
    }
    const key = `${f.id}:${offset}`;
    let live = true;
    pageState = { key, outcome: 'pending' };
    requestField({ market: f.market, id: f.id, offset, limit: 30 }).then((outcome) => {
      if (live) pageState = { key, outcome };
    });
    return () => {
      live = false;
    };
  });
  const page = $derived<FieldMembersData | null>(pageState && pageState.outcome !== 'pending' && pageState.outcome.kind === 'ready' ? pageState.outcome.env.data : null);

  const sector = $derived(kind === 'S' && selected && tree ? (tree.sectors.find((s) => s.id === selected.slice(2)) ?? null) : null);
  const sectorName = (id: string | null): string | null => (id === null ? null : (tree?.sectors.find((s) => s.id === id)?.name ?? id));
  const fieldName = (id: string): string => tree?.fields.find((f) => f.id === id)?.name ?? id;
  const links = $derived(selected && graph ? neighbours(graph, selected) : []);
  const fund = $derived.by(() => {
    if (kind !== 'E' || !selected || !focusRel) return null;
    const id = selected.split(':').slice(2).join(':');
    return {
      membership: focusRel.memberships.find((m) => m.kind === 'SECTOR_ETF' && m.id === id) ?? null,
      group: focusRel.groups.find((g) => g.kind === 'SECTOR_ETF' && g.id === id) ?? null,
    };
  });
  const link = $derived(kind === 'L' && selected && focusRel ? (focusRel.links.find((l) => `L:${l.relation_id}` === selected) ?? null) : null);

  function cell(v: number | null, unit: '%' | '%p' = '%p'): string {
    return pctText(v, unit) ?? '—';
  }
</script>

<aside class="panel" aria-label="선택한 노드 정보">
  {#if selected === null}
    <p class="muted">그림의 점을 누르면 그 섹터·분야·종목의 정보가 여기 나옵니다. 누르기만 해서는 중심이 바뀌지 않습니다 — [중심으로]를 누를 때만 바뀝니다.</p>
  {:else}
    <div class="bar">
      <button type="button" class="ghost" onclick={() => onselect(null)}>선택 해제</button>
    </div>

    {#if inst}
      {@const i = inst}
      <section>
        <p class="title"><b>{rel?.center.name ?? graph?.nodes.find((n) => n.id === selected)?.label ?? i.code}</b> <span class="mono">{i.code}</span></p>
        {#if rel}<p class="dim">{WORD[rel.market]} {rel.center.board} · 시총 {mcapText(rel.center.mcap, rel.center.mcap_unit) ?? '없음'}</p>{/if}
        <div class="actions">
          <button type="button" onclick={() => oncenter({ kind: 'instrument', market: i.market, code: i.code })}>중심으로</button>
          <button type="button" onclick={() => onopen(i.market, i.code)}>종목분석</button>
          <button type="button" onclick={(e) => onquick(i.market, i.code, e.currentTarget)}>빠른 보기</button>
        </div>
      </section>
      {#if !rel}
        {#if relState && relState.outcome !== 'pending' && relState.outcome.kind === 'error'}
          <p class="muted">{describeError(relState.outcome.error)}</p>
        {:else}
          <SkLines lines={6} />
        {/if}
      {:else}
        <section>
          <p class="k">섹터 경로</p>
          <p>
            {#if rel.path.sector}{rel.path.sector.name}{:else}<span class="muted" use:tip={rel.path.sector_blank_reason}>섹터 없음</span>{/if}
            →
            {#if rel.path.field}
              <button type="button" class="link" onclick={() => rel.path.field && onselect(fieldNode(rel.path.field.id))}>{rel.path.field.name}</button>
            {:else}<span class="muted">{rel.path.field_blank_reason ?? '분야 없음'}</span>{/if}
            → {rel.center.name}
          </p>
          {#if rel.path.sector_blank_reason && rel.path.field}<p class="basis">{rel.path.sector_blank_reason}</p>{/if}
        </section>
        <section>
          <p class="k">소속 {#if rel.sectors_spanned.length > 1}<span class="multi">여러 섹터에 걸침 · {rel.sectors_spanned.map((s) => sectorName(s)).join(' · ')}</span>{/if}</p>
          <ul class="plain">
            {#each rel.memberships as m (m.kind + m.id)}
              <li><Term domain="membership" code={m.kind} /> · {m.name ?? m.id}{m.sector ? ` · 섹터 ${sectorName(m.sector)}` : ''} <span class="basis">({m.source}{m.as_of ? ` · ${m.as_of}` : ''})</span></li>
            {:else}
              <li class="muted">소속 없음 — {rel.path.field_blank_reason ?? '생산자 분류 없음'}</li>
            {/each}
          </ul>
        </section>
        <section>
          <p class="k">상대강도 {#if rel.rs}· 기준일 {rel.rs.as_of ?? '없음'} · 시장 = {rel.rs.benchmark.name ?? rel.rs.benchmark.instrument_id ?? '—'}{/if}</p>
          {#if !rel.rs}
            <p class="muted">상대강도 없음</p>
          {:else}
            {#if rel.rs.blank_reason}<p class="muted">{rel.rs.blank_reason}</p>{/if}
            <table class="rs">
              <thead><tr><th></th>{#each rel.rs.windows as w (w.window)}<th class:on={w.window === window}>{w.window}세션{w.base_date ? ` (${w.base_date}~)` : ''}</th>{/each}</tr></thead>
              <tbody>
                <tr><th>수익률</th>{#each rel.rs.windows as w (w.window)}<td class="tnum" use:tip={w.blank_reason}>{cell(w.return_pct, '%')}</td>{/each}</tr>
                <tr><th>vs 분야</th>{#each rel.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.vs_field_pct)}">{cell(w.vs_field_pct)}</td>{/each}</tr>
                <tr><th>vs 섹터</th>{#each rel.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.vs_sector_pct)}">{cell(w.vs_sector_pct)}</td>{/each}</tr>
                <tr><th>vs 시장</th>{#each rel.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.vs_market_pct)}">{cell(w.vs_market_pct)}</td>{/each}</tr>
                <tr><th>분야 안 자리</th>{#each rel.rs.windows as w (w.window)}<td class="tnum">{w.rank_in_field ? `${w.rank_in_field.rank} / ${w.rank_in_field.of}` : '—'}</td>{/each}</tr>
                <tr><th>분야 vs 섹터</th>{#each rel.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.field_vs_sector_pct)}">{cell(w.field_vs_sector_pct)}</td>{/each}</tr>
                <tr><th>섹터 vs 시장</th>{#each rel.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.sector_vs_market_pct)}">{cell(w.sector_vs_market_pct)}</td>{/each}</tr>
              </tbody>
            </table>
            {#each rel.rs.windows.filter((w) => w.blank_reason) as w (w.window)}
              <p class="basis">{w.window}세션: {w.blank_reason}</p>
            {/each}
            <p class="basis">가중 = {rel.rs.weight_basis.source}{rel.rs.weight_basis.as_of ? ` ${rel.rs.weight_basis.as_of}` : ''}{rel.rs.weight_basis.note ? ` — ${rel.rs.weight_basis.note}` : ''}</p>
          {/if}
        </section>
        <section>
          <p class="k">관계선(종류 · 출처)</p>
          <ul class="plain">
            {#each rel.links as l (l.relation_id)}
              <li><Term domain="edgeKind" code="LINKED" /> → {l.other.name ?? l.other.code}{l.other.market ? ` (${WORD[l.other.market]})` : ''} · {l.label ?? l.relation_type ?? ''} <span class="basis">확인 {l.verified_at ?? '날짜 없음'}{#if l.evidence_url} · <a href={l.evidence_url} target="_blank" rel="noopener noreferrer">근거 원문</a>{/if}</span></li>
            {/each}
            {#each rel.edge_kinds.filter((k) => k.level === 'INSTRUMENT' && k.kind !== 'LINKED') as k (k.kind)}
              {@const mine = k.markets.find((m) => m.market === rel.market)}
              <li class:muted={mine?.status !== 'OK'}><Term domain="edgeKind" code={k.kind} /> · <Term domain="edgeStatus" code={mine?.status ?? null} /> <span class="basis">({k.source}){mine?.blank_reason ? ` — ${mine.blank_reason}` : ''}</span></li>
            {/each}
            {#if rel.links.length === 0}<li class="muted">연계 자산 — {rel.links_blank_reason ?? '없음'}</li>{/if}
          </ul>
        </section>
        <section>
          <p class="k">봇이 아는 것</p>
          <p use:tip={rel.bot.lake.blank_reason}><Term domain="lakeCoverage" code={rel.bot.lake.status} />{#if rel.bot.lake.status === 'OK'}{` · ${rel.bot.lake.first_date} ~ ${rel.bot.lake.last_date} · ${rel.bot.lake.sessions}세션`}{/if}</p>
          <p use:tip={rel.bot.runtime.blank_reason}>
            러너 원천 <Term domain="runtimeSource" code={rel.bot.runtime.status} />
            {#if rel.bot.runtime.bound !== null} · {rel.bot.runtime.bound ? '배포 종목' : '배포 종목 아님'}{/if}
            {#if rel.bot.runtime.held !== null && rel.bot.runtime.held > 0} · 보유 {rel.bot.runtime.held}{/if}
          </p>
          {#each rel.bot.runtime.candidates as c (c.candidate_id)}
            <p class="mono small">{c.strategy_id} · <Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}</p>
          {/each}
        </section>
      {/if}
    {:else if field}
      {@const rs = rsAt(field.rs, window)}
      <section>
        <p class="title"><b>{field.name}</b> <span class="dim">{WORD[field.market]} 분야</span></p>
        <p class="dim">섹터 {field.sector ? sectorName(field.sector) : '없음'} · {field.count.toLocaleString('ko-KR')}종목 · 기준일 봉 {field.with_bars.toLocaleString('ko-KR')}</p>
        {#if field.sector_blank_reason}<p class="basis">{field.sector_blank_reason}</p>{/if}
        <p class="basis">원천 = {field.source.kind === 'KIS' ? `KIS 지수업종 ${field.source.codes?.join(' · ') ?? ''}` : `NASDAQ ${field.source.us_sector ?? ''} / ${field.source.industry ?? '세부 업종 없음'}`}</p>
        {#if field.sector}
          <div class="actions"><button type="button" onclick={() => field.sector && oncenter({ kind: 'sector', id: field.sector })}>이 섹터 중심으로</button></div>
        {/if}
      </section>
      <section>
        <p class="k">상대강도(분야 = 시총 가중)</p>
        <table class="rs">
          <thead><tr><th></th>{#each field.rs as w (w.window)}<th class:on={w.window === window}>{w.window}세션</th>{/each}</tr></thead>
          <tbody>
            <tr><th>수익률</th>{#each field.rs as w (w.window)}<td class="tnum">{cell(w.return_pct, '%')}</td>{/each}</tr>
            <tr><th>vs 섹터</th>{#each field.rs as w (w.window)}<td class="tnum tone-{tone(w.vs_sector_pct)}">{cell(w.vs_sector_pct)}</td>{/each}</tr>
            <tr><th>vs 시장</th>{#each field.rs as w (w.window)}<td class="tnum tone-{tone(w.vs_market_pct)}">{cell(w.vs_market_pct)}</td>{/each}</tr>
            <tr><th>쓴 종목</th>{#each field.rs as w (w.window)}<td class="tnum">{w.members_used}</td>{/each}</tr>
          </tbody>
        </table>
        {#if rs?.blank_reason}<p class="basis">{rs.blank_reason}</p>{/if}
      </section>
      {#if tree}
        {@const pairs = tree.field_edges.filter((e) => e.a === field.id || e.b === field.id)}
        <section>
          <p class="k">대응 분야({field.market === 'KR' ? '미장' : '국장'}) · <Term domain="reviewState" code={tree.taxonomy.review?.state ?? null} /></p>
          <ul class="plain">
            {#each pairs as e (e.a + e.b)}
              {@const other = e.a === field.id ? e.b : e.a}
              <li><button type="button" class="link" onclick={() => onselect(fieldNode(other))}>{fieldName(other)}</button> <span class="basis">— {e.basis}</span></li>
            {:else}
              <li class="muted">선언된 대응 분야 없음</li>
            {/each}
          </ul>
        </section>
      {/if}
      <section>
        <p class="k">구성 종목(시총 순 · 선두 = 시총이 있는 앞의 3)</p>
        {#if !pageState || pageState.outcome === 'pending'}
          <SkLines lines={5} />
        {:else if pageState.outcome.kind === 'error'}
          <p class="muted">{describeError(pageState.outcome.error)}</p>
        {:else if page}
          <table class="members">
            <thead><tr><th>종목</th><th>시총</th><th>{window}세션</th><th>vs 분야</th><th>자리</th></tr></thead>
            <tbody>
              {#each page.members as m (m.code)}
                {@const r = rsAt(m.rs, window)}
                <tr class:leader={m.leader}>
                  <td><button type="button" class="link" onclick={() => onselect(`I:${page.market}:${m.code}`)}>{m.name}</button> <span class="mono dim">{m.code}</span>{#if m.leader} <span class="tag">선두</span>{/if}</td>
                  <td class="tnum dim">{mcapText(m.mcap, page.mcap_unit) ?? '—'}</td>
                  <td class="tnum" use:tip={r?.blank_reason ?? null}>{cell(r?.return_pct ?? null, '%')}</td>
                  <td class="tnum tone-{tone(r?.vs_field_pct ?? null)}">{cell(r?.vs_field_pct ?? null)}</td>
                  <td class="tnum dim">{r?.rank_in_field ? `${r.rank_in_field.rank}/${r.rank_in_field.of}` : '—'}</td>
                </tr>
              {/each}
            </tbody>
          </table>
          <div class="pager">
            <span class="dim">{page.offset + 1}–{page.offset + page.members.length} / {page.total.toLocaleString('ko-KR')}</span>
            <button type="button" disabled={page.offset === 0} onclick={() => (pageOffset = Math.max(0, page.offset - page.limit))}>이전</button>
            <button type="button" disabled={page.next_offset === null} onclick={() => page.next_offset !== null && (pageOffset = page.next_offset)}>다음</button>
          </div>
        {/if}
      </section>
    {:else if sector}
      <section>
        <p class="title"><b>{sector.name}</b> <span class="dim">섹터 · NASDAQ {sector.us_sector}</span></p>
        <div class="actions"><button type="button" onclick={() => oncenter({ kind: 'sector', id: sector.id })}>이 섹터 중심으로</button></div>
      </section>
      {#each sector.markets as m (m.market)}
        {@const rs = rsAt(m.rs, window)}
        <section>
          <p class="k">{WORD[m.market]} 부분 · 분야 {m.fields} · {m.count.toLocaleString('ko-KR')}종목</p>
          <p>
            {window}세션 수익률 <span class="tnum">{cell(rs?.return_pct ?? null, '%')}</span> · vs 시장 <span class="tnum tone-{tone(rs?.vs_market_pct ?? null)}">{cell(rs?.vs_market_pct ?? null)}</span>
            <span class="dim">(쓴 종목 {rs?.members_used ?? 0})</span>
          </p>
          {#if rs?.blank_reason}<p class="basis">{rs.blank_reason}</p>{/if}
        </section>
      {/each}
    {:else if fund}
      <section>
        <p class="title"><b>{fund.membership?.name ?? fund.group?.name ?? selected}</b> <span class="dim">섹터 ETF</span></p>
        <p class="basis">{fund.membership?.source ?? ''}{fund.membership?.as_of ? ` · 편입 기준 ${fund.membership.as_of}` : ''} · 선언 섹터 {sectorName(fund.membership?.sector ?? null) ?? '없음'}</p>
        {#if fund.group}
          <p class="k">함께 편입된 종목(시총 큰 순 · {fund.group.peer_count})</p>
          <ul class="plain">
            {#each fund.group.members as m (m.code)}
              <li><button type="button" class="link" onclick={() => focusRel && onselect(`I:${focusRel.market}:${m.code}`)}>{m.name}</button> <span class="mono dim">{m.code}</span></li>
            {:else}
              <li class="muted">{fund.group.blank_reason ?? '2단계 응답에만 실림'}</li>
            {/each}
          </ul>
        {/if}
      </section>
    {:else if link}
      <section>
        <p class="title"><b>{link.other.name ?? link.other.code}</b> <span class="dim">연계 자산</span></p>
        <p>{link.label ?? ''} · <Term domain="relationType" code={link.relation_type} /></p>
        <p class="basis">확인 {link.verified_at ?? '날짜 없음'}{#if link.evidence_url} · <a href={link.evidence_url} target="_blank" rel="noopener noreferrer">근거 원문</a>{/if}{link.other.blank_reason ? ` · ${link.other.blank_reason}` : ''}</p>
        {#if link.other.market}
          {@const m = link.other.market}
          <div class="actions"><button type="button" onclick={() => oncenter({ kind: 'instrument', market: m, code: link.other.code })}>중심으로</button></div>
        {/if}
      </section>
    {/if}

    {#if links.length}
      <section>
        <p class="k">그림에서 이어진 것</p>
        <ul class="plain">
          {#each links as { edge, other } (edge.id)}
            <li><Term domain="edgeKind" code={edge.kind} /> · <button type="button" class="link" onclick={() => onselect(other.id)}>{other.label}</button>{#if edge.kind === 'CROSS_MARKET_FIELD' && edge.basis}<span class="basis"> — {edge.basis}</span>{/if}</li>
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</aside>

<style>
  .panel {
    display: grid;
    align-content: start;
    gap: var(--sp-12, 12px);
    font-size: var(--fs-14);
    min-width: 0;
  }

  section {
    display: grid;
    gap: 4px;
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }

  .bar {
    display: flex;
    justify-content: flex-end;
  }

  .title {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .multi {
    color: var(--ink);
    font-weight: 600;
    margin-left: 6px;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .actions button,
  .pager button,
  .ghost {
    padding: 3px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  .ghost {
    border-color: transparent;
    color: var(--ink3);
  }

  .link {
    color: var(--ink);
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 2px;
    padding: 0;
  }

  .plain {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 3px;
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

  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .small {
    font-size: var(--fs-12);
  }

  table {
    border-collapse: collapse;
    width: 100%;
    font-size: var(--fs-13);
  }

  th,
  td {
    text-align: right;
    padding: 2px 6px;
    border-bottom: 1px solid var(--line);
  }

  th:first-child,
  td:first-child {
    text-align: left;
  }

  thead th {
    color: var(--ink3);
    font-weight: 400;
  }

  thead th.on {
    color: var(--ink);
    font-weight: 600;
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

  tr.leader td:first-child {
    font-weight: 600;
  }

  .tag {
    font-size: var(--fs-11, 11px);
    color: var(--ink2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 0 4px;
  }

  .pager {
    display: flex;
    gap: 6px;
    align-items: center;
    justify-content: flex-end;
  }
</style>
