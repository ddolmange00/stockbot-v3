<script lang="ts">
  /**
   * 시장 지도 서브탭 — plan/UI.md §5.7 M1(캔버스 9/12) · M2(옆 패널 3/12), 원천 = §21 `ui.market_map.v1`(보고 있는 시장 하나만 받는다).
   * 구 `/v2` 를 흡수했고 대표님 #13 을 고쳤다: 종목을 누르면 서버가 선언한 연결(같은 업종·세부 업종·섹터 ETF·연계 자산)로
   * 이어진 종목만 강조하고 나머지는 흐린다. 분류가 없는 종목(업종 없음)은 아무것도 잇지 않는다.
   * 클릭 = 선택·강조 + 옆 패널 요약, [빠른 보기] = P-01, [관계망에서 보기] = 관계망 서브탭, [종목분석] = 종목분석 페이지.
   * 오늘 등락 색·관계 세기 같은 값은 생산자가 없어 서버의 계약 공백 줄로만 말한다.
   */
  import { demandTopics, desk, requestRelations } from '../../data/client.svelte';
  import type { AtlasMarket, MarketMapData, RelationshipGraphData } from '../../data/atlas';
  import { describeError, type AtlasTopicId, type RelationsOutcome } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath, tabPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Unsupported from '../../widgets/state/Unsupported.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import MapCanvas from './MapCanvas.svelte';
  import { atlasSelection } from './selection.svelte';
  import { botLine, connected, groupLabel, mcapText, search } from './view';

  const MARKETS = [
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ] as const;
  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };

  const market = $derived(atlasSelection.market);
  const topicId = $derived<AtlasTopicId>(market === 'KR' ? 'atlasMapKr' : 'atlasMapUs');
  $effect(() => demandTopics('atlas-map', [topicId]));
  const topic = $derived(market === 'KR' ? desk.atlasMapKr : desk.atlasMapUs);

  let canvasRef = $state<ReturnType<typeof MapCanvas> | undefined>(undefined);
  let query = $state('');
  let sectorFilter = $state<number | null>(null);
  let hover = $state<{ index: number; x: number; y: number } | null>(null);
  let detail = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);

  function selectedIndex(data: MarketMapData): number | null {
    const code = atlasSelection.code;
    if (code === null) return null;
    const i = data.nodes.findIndex((n) => n.code === code);
    return i >= 0 ? i : null;
  }

  function choose(data: MarketMapData, index: number | null, focus = false): void {
    atlasSelection.pick(data.market, index === null ? null : data.nodes[index].code);
    if (index !== null && focus) canvasRef?.focusNode(index);
  }

  function setMarket(m: AtlasMarket): void {
    if (m === market) return;
    sectorFilter = null;
    query = '';
    atlasSelection.pick(m, null);
  }

  // 고른 종목의 "봇이 아는 것"(레이크 일봉 · 러너)은 관계망 1단계 응답에서 읽는다(요청 한 번, 약 4KB).
  $effect(() => {
    const code = atlasSelection.code;
    const m = atlasSelection.market;
    if (code === null) {
      detail = null;
      return;
    }
    const key = `${m}:${code}`;
    let live = true;
    detail = { key, outcome: 'pending' };
    requestRelations({ market: m, code, depth: 1 }).then((outcome) => {
      if (live) detail = { key, outcome };
    });
    return () => {
      live = false;
    };
  });

  function onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape' && atlasSelection.code !== null) {
      atlasSelection.pick(market, null);
      e.stopPropagation();
    }
  }

  function relationData(): RelationshipGraphData | null {
    if (!detail || detail.outcome === 'pending' || detail.outcome.kind !== 'ready') return null;
    return detail.outcome.env.data;
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="atlas-map">
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<div class="sk"><SkLines lines={10} /></div>{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const sel = selectedIndex(d)}
      {@const conn = sel !== null ? connected(d, sel) : null}
      {@const lake = d.bot.lake}
      <!-- 요약(맨 위) -->
      <header class="summary">
        <Segmented label="시장" options={MARKETS} value={market} onchange={setMarket} />
        {#if d.status === 'READY'}
          <p class="lead">
            {WORD[d.market]} <b class="tnum">{d.counts.nodes.toLocaleString('ko-KR')}</b>종목 · 업종 {d.counts.sectors} · 업종 분류 있음 {d.counts.sector_assigned.toLocaleString('ko-KR')} · 시총 있음 {d.counts.mcap_known.toLocaleString('ko-KR')}
            · 봇 레이크 일봉 {lake.nodes_with_bars.toLocaleString('ko-KR')}종목{d.bot.bound_count > 0 ? ` · 배포 종목 ${d.bot.bound_count}` : ''}{d.bot.candidate_count > 0 ? ` · 열린 후보 ${d.bot.candidate_count}` : ''}{d.bot.held_count > 0 ? ` · 보유 ${d.bot.held_count}` : ''}
          </p>
        {:else}
          <p class="lead blank">{WORD[d.market]} 지도 준비 안 됨 — {d.blank_reason ?? '사유 미제공'}</p>
        {/if}
        <p class="asof">
          {#each d.sources_as_of as s (s.source)}
            <span use:tip={s.blank_reason ?? (s.fetched_at ? `받은 시각 ${s.fetched_at}` : null)}>{s.source} {s.as_of ?? '기준일 없음'}</span>
          {/each}
          <span>생성 {kstStamp(env.generated_at, now.ms)}</span>
        </p>
      </header>

      <div class="grid">
        <!-- M1 캔버스 -->
        <section class="m1" aria-label="시장 지도">
          <div class="canvas">
            <MapCanvas bind:this={canvasRef} data={d} highlight={conn ? conn.nodes : null} selected={sel} {sectorFilter} onselect={(i) => choose(d, i)} onhover={(h) => (hover = h)} />
            {#if hover}
              {@const n = d.nodes[hover.index]}
              <div class="hover" style:left="{hover.x + 14}px" style:top="{hover.y + 14}px" aria-hidden="true">
                <b>{n.name}</b> <span class="mono">{n.code}</span><br />
                {groupLabel(d.sectors[n.sector])} · {mcapText(n.mcap, d.mcap_unit) ?? '시총 없음'}
              </div>
            {/if}
          </div>
          <p class="hint">휠 = 확대 · 끌기 = 이동 · 클릭 = 선택(연결 종목만 강조) · 업종 원 빈 곳 = 그 업종 확대 · 더블클릭 = 전체 · Esc = 선택 해제 · 고리 = 봇이 아는 종목 · 점선 원 = 분류 없음(잇지 않음)</p>
          <div class="gaps">
            {#each d.gaps as g (g.field)}
              <ContractGap field={g.field === 'day_change' ? '색 = 오늘 등락' : g.field === 'business_relations' ? '사업 관계' : g.field === 'market_transmission' ? '전파 강도' : g.field === 'theme_exposure' ? '테마 노출' : g.field === 'instrument_capability' ? '종목별 능력 상태' : g.field} reason={g.reason} compact />
            {/each}
          </div>
        </section>

        <!-- M2 옆 패널 -->
        <aside class="m2" aria-label="옆 패널">
          <label class="search">
            <span class="k">검색</span>
            <input type="search" placeholder="이름 또는 코드" bind:value={query} autocomplete="off" />
          </label>
          {#if query.trim()}
            {@const hits = search(d, query)}
            <ul class="hits">
              {#each hits as i (d.nodes[i].code)}
                <li><button type="button" onclick={() => choose(d, i, true)}>{d.nodes[i].name} <span class="mono">{d.nodes[i].code}</span></button></li>
              {:else}
                <li class="muted">이 지도에 없음</li>
              {/each}
            </ul>
          {/if}

          {#if sel !== null && conn}
            {@const n = d.nodes[sel]}
            {@const rel = relationData()}
            {@const outcome = detail?.outcome ?? null}
            <section class="picked" aria-label="선택 종목">
              <h3>{n.name} <span class="mono">{n.code}</span></h3>
              <dl>
                <div><dt>시장구분</dt><dd>{n.board}</dd></div>
                <div><dt>업종</dt><dd>{groupLabel(d.sectors[n.sector])}{d.sectors[n.sector].connects ? '' : ' — 잇지 않음'}</dd></div>
                {#if d.market === 'US'}
                  <div><dt>세부 업종</dt><dd>{n.industry !== null ? groupLabel(d.industries[n.industry]) : '없음'}</dd></div>
                  <div><dt>섹터 ETF</dt><dd>{n.fund !== null ? `${d.funds[n.fund].code} · ${d.funds[n.fund].name ?? ''}` : '편입 없음'}</dd></div>
                {/if}
                <div><dt>시총</dt><dd class="tnum">{mcapText(n.mcap, d.mcap_unit) ?? '없음(생산자 값 없음)'}</dd></div>
              </dl>
              <p class="k">연결(서버 기준)</p>
              <ul class="conn">
                {#each d.link_kinds as k (k.kind)}
                  <li>
                    {#if k.status === 'OK'}
                      <span use:tip={k.basis}>{k.label}</span> <b class="tnum">{conn.byKind[k.kind] ?? 0}</b>
                    {:else if k.status === 'UNSUPPORTED'}
                      <Unsupported market={WORD[d.market]} reason={k.blank_reason ?? k.basis} />
                    {:else}
                      <span class="muted" use:tip={k.blank_reason}>{k.label} — <Term domain="linkKind" code={k.status} /></span>
                    {/if}
                  </li>
                {/each}
              </ul>
              {#each conn.external as x (x.relation_id)}
                <p class="ext">연계 자산 · {x.label ?? x.relation_id} → {x.market ? WORD[x.market as AtlasMarket] : '시장 미상'} {x.code}</p>
              {/each}
              <p class="k">봇이 아는 것</p>
              <ul class="bot">
                <li>{botLine(d, n) ?? '러너: 이 종목을 다루는 기록 없음'}</li>
                {#if outcome === 'pending'}
                  <li class="muted">레이크 일봉 확인 중…</li>
                {:else if outcome !== null && outcome.kind === 'error'}
                  <li class="muted">레이크·러너 상세를 못 받음 — {describeError(outcome.error)}</li>
                {:else if rel}
                  <li use:tip={rel.bot.lake.blank_reason}>
                    <Term domain="lakeCoverage" code={rel.bot.lake.status} />{#if rel.bot.lake.status === 'OK'}{` · ${rel.bot.lake.first_date} ~ ${rel.bot.lake.last_date} · ${rel.bot.lake.sessions}세션`}{/if}
                  </li>
                  <li use:tip={rel.bot.runtime.blank_reason}>러너 원천 <Term domain="runtimeSource" code={rel.bot.runtime.status} />{#if rel.bot.runtime.candidates.length} · 후보 {#each rel.bot.runtime.candidates as c, ci (c.candidate_id)}{ci ? ', ' : ''}<Term domain="candidateState" code={c.state} />{/each}{/if}</li>
                {/if}
              </ul>
              <div class="acts">
                <button type="button" onclick={(e) => overlays.open('drawer', { type: 'symbol', market: d.market, code: n.code }, { returnFocus: e.currentTarget })}>빠른 보기</button>
                <a href={router.href(tabPath('atlas', 'graph'))}>관계망에서 보기</a>
                <a href={router.href(analysisPath(d.market, n.code))}>종목분석</a>
              </div>
            </section>
          {:else}
            <p class="muted pick-hint">지도에서 종목을 누르거나 검색하면 그 종목과 서버가 연결로 선언한 종목만 강조됩니다.</p>
          {/if}

          <section class="legend" aria-label="업종 범례(필터)">
            <p class="k">업종 범례 <span class="muted">— 누르면 그 업종만</span></p>
            <ul>
              {#each d.sectors as g, gi (g.id)}
                <li>
                  <button type="button" aria-pressed={sectorFilter === gi} onclick={() => (sectorFilter = sectorFilter === gi ? null : gi)}>
                    <span class="nm">{groupLabel(g)}{#if d.sectors.some((o) => o !== g && o.name !== null && o.name === g.name)}<span class="mono"> {g.code}</span>{/if}</span><span class="tnum ct">{g.count.toLocaleString('ko-KR')}</span>
                  </button>
                </li>
              {/each}
            </ul>
          </section>

          <section class="kinds" aria-label="연결 기준">
            <p class="k">연결 기준</p>
            {#each d.link_kinds as k (k.kind)}
              <p class="kind"><b>{k.label}</b> — {k.basis}{#if k.status !== 'OK'} · <Term domain="linkKind" code={k.status} />{/if}</p>
            {/each}
            {#if d.links.length === 0}<p class="muted">연계 자산 — {d.links_blank_reason ?? '사유 미제공'}</p>{/if}
          </section>
          {#if d.row_defects.length}
            <p class="muted" use:tip={d.row_defects.map((r) => `${r.code}: ${r.reason}`).join('\n')}>형식 결함 행 {d.row_defects.length}건 — 지도에 싣지 않음</p>
          {/if}
          <p class="muted">러너 원천 · {say('runtimeSource', d.bot.runtime_source?.status ?? null, '모름')}{d.bot.runtime_source?.blank_reason ? ` — ${d.bot.runtime_source.blank_reason}` : ''}</p>
        </aside>
      </div>
    {/snippet}
  </TopicBody>
</div>

<style>
  .atlas-map {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .sk {
    padding: 8px 0;
  }

  .summary {
    display: grid;
    gap: 6px;
  }

  .lead {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .lead.blank {
    color: var(--ink2);
  }

  .asof {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .grid {
    display: grid;
    grid-template-columns: minmax(0, 9fr) minmax(0, 3fr);
    gap: var(--sp-16);
  }

  .m1 {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .canvas {
    position: relative;
    height: max(480px, 68vh);
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .hover {
    position: absolute;
    z-index: 2;
    pointer-events: none;
    max-width: 280px;
    padding: 6px 10px;
    background: var(--s2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .hint {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gaps {
    display: grid;
    gap: 2px;
  }

  .m2 {
    display: grid;
    align-content: start;
    gap: var(--sp-16);
    min-width: 0;
    font-size: var(--fs-14);
  }

  .search {
    display: grid;
    gap: 4px;
  }

  .search input {
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
    font-size: var(--fs-14);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .hits,
  .conn,
  .bot,
  .legend ul {
    display: grid;
    gap: 2px;
    list-style: none;
    padding: 0;
    margin: 0;
  }

  .hits button,
  .legend button {
    width: 100%;
    display: flex;
    justify-content: space-between;
    gap: 8px;
    text-align: left;
    padding: 4px 6px;
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  .hits button:hover,
  .legend button:hover {
    background: var(--s1);
  }

  .legend button[aria-pressed='true'] {
    background: var(--accent-soft);
  }

  .legend ul {
    max-height: 320px;
    overflow-y: auto;
  }

  .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .ct {
    color: var(--ink2);
  }

  .picked {
    display: grid;
    gap: 8px;
    border-top: 1px solid var(--line);
    padding-top: 10px;
  }

  .picked h3 {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
  }

  dl {
    display: grid;
    gap: 2px;
  }

  dl > div {
    display: flex;
    gap: 8px;
  }

  dt {
    flex: none;
    width: 72px;
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  dd {
    min-width: 0;
    overflow-wrap: anywhere;
    color: var(--ink);
  }

  .ext {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .acts button,
  .acts a {
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .kind {
    font-size: var(--fs-12);
    color: var(--ink2);
    line-height: 1.5;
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

  @media (max-width: 1100px) {
    .grid {
      grid-template-columns: minmax(0, 1fr);
    }

    .canvas {
      height: 60vh;
    }
  }
</style>
