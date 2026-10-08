<script lang="ts">
  /**
   * 지도·자료실 > 시장 지도 = **흐름 지도**(plan/UI.md §5.7.1 · 2026-10-08 대표님 "지금의 지도 섹터맵을 이거로 대체").
   * 시장 → 섹터 → 분야 → 종목을 내려가며 단계마다 "부모보다 강한가"를 본다. x = 긴 창(60세션) 부모 대비, y = 짧은 창(20세션) 부모 대비,
   * 원 넓이 = 시총, 색 = 고른 창 부모 대비 부호. 모든 값은 `ui.sector_graph.v1`(관계망과 같은 주제)의 서버 값 — 화면은 고르고 놓을 뿐이다.
   * 꼬리·재생·사분면 체류·지수 시계열·섹터/분야 비중은 §21.3 생산자 뒤(계약 공백으로 자리만). 5세션 창은 서버가 실으면 창 선택에 그대로.
   * 옛 시장 지도의 구획은 §5.7.1 표대로 모두 옮겼다(요약 수치·출처·검색·선택 종목 패널·연결 기준·형식 결함·러너 원천).
   */
  import { demandTopics, desk } from '../../../data/client.svelte';
  import type { AtlasMarket, MarketMapData, SectorGraphData } from '../../../data/atlas';
  import type { AtlasTopicId } from '../../../data/protocol';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import { pctText } from '../graph';
  import RunnerSectors from '../RunnerSectors.svelte';
  import { atlasSelection } from '../selection.svelte';
  import { mcapText } from '../view';
  import BridgeView from './BridgeView.svelte';
  import Detail from './Detail.svelte';
  import FlowCanvas from './FlowCanvas.svelte';
  import Ladder from './Ladder.svelte';
  import {
    axisWindows,
    bridgeRows,
    coords,
    decomposition,
    findRows,
    levelView,
    pathOfName,
    pathOfRow,
    quadrantOf,
    quadrantWords,
    ROOT,
    shareText,
    sortItems,
    summarize,
    validPath,
    valueAt,
    windowsOf,
    type FlowPath,
  } from './model';
  import RelView from './RelView.svelte';
  import { sceneOf } from './scene';
  import { flowState, type FlowView } from './state.svelte';

  const MARKETS = [
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ] as const;
  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const KIND_WORD = { MARKET: '섹터', SECTOR: '분야', FIELD: '종목' } as const;

  const market = $derived(atlasSelection.market);
  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  const mapTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasMapKr' : 'atlasMapUs');
  $effect(() => demandTopics('atlas-flow', [graphTopic, mapTopic]));
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const mState = $derived(market === 'KR' ? desk.atlasMapKr : desk.atlasMapUs);
  const doc = $derived<SectorGraphData | null>(gState.env?.data ?? null);
  const map = $derived<MarketMapData | null>(mState.env?.data ?? null);

  // 주소로 온 자리(/atlas/map/:market(/:이름) — 브리핑 섹터 구역·섹터 퀵, §5.7.2) → 한 번 맡긴다.
  let lastEntry = '';
  $effect(() => {
    const r = router.route;
    if (r.kind !== 'page' || r.page !== 'atlas' || r.tab !== 'map' || (r.market !== 'KR' && r.market !== 'US')) return;
    const k = `${r.market}|${r.symbol ?? ''}`;
    if (k === lastEntry) return;
    lastEntry = k;
    flowState.open(r.market, r.symbol, null);
  });

  // 다른 화면이 맡긴 자리 — 시장부터 맞추고, 문서가 오면 이름이 같은 단계를 연다.
  let note = $state<string | null>(null);
  $effect(() => {
    const req = flowState.request;
    if (!req) return;
    if (req.market && req.market !== atlasSelection.market) {
      atlasSelection.market = req.market;
      return;
    }
    if (!doc || doc.market !== atlasSelection.market) return;
    flowState.request = null;
    note = null;
    if (req.code) {
      const i = doc.rows.findIndex((r) => r.code === req.code);
      if (i >= 0) {
        go(pathOfRow(doc, i), `I:${req.code}`, 'none');
        return;
      }
    }
    if (req.name) {
      const p = pathOfName(doc, req.name);
      if (p) {
        go(p, null, 'none');
        return;
      }
      note = `브리핑의 '${req.name}' 과 이름이 같은 분야·섹터가 이 지도 분류에 없어 시장 단계로 열었다`;
    }
    go(ROOT, null, 'none');
  });

  const path = $derived<FlowPath>(doc ? validPath(doc, flowState.path) : ROOT);
  const axes = $derived(doc ? axisWindows(doc) : { long: 60, short: 20 });
  const windows = $derived(doc ? windowsOf(doc) : [20, 60]);
  const win = $derived(windows.includes(flowState.window) ? flowState.window : axes.short);
  const view = $derived(doc ? levelView(doc, path) : null);

  // 봇이 지금 다루는 종목(열린 후보·보유) — 시장 지도 `bot_states` 그대로. 배포 유니버스(거의 전 종목)는 표지에서 뺀다(아래 상세에는 그대로).
  const botCodes = $derived.by(() => {
    const s = new Set<string>();
    if (!map) return s;
    for (const n of map.nodes) {
      if (n.bot === null) continue;
      const b = map.bot_states[n.bot];
      if (b.candidates > 0 || b.held > 0) s.add(n.code);
    }
    return s;
  });

  const build = $derived(view && doc ? sceneOf(view, axes, win, doc.mcap_unit, botCodes) : null);
  const sorted = $derived(view ? sortItems(view.items, flowState.sort, axes) : []);
  const order = $derived(sorted.filter((it) => build?.scene.items.some((s) => s.key === it.key)).map((it) => it.key));
  const summary = $derived(view ? summarize(view, axes) : null);
  const bridges = $derived(doc ? bridgeRows(doc, path) : []);

  // 전환 요청 — 단계가 바뀔 때만(seq). 값이 새로 오면 그대로 바꾼다.
  let motion = $state<{ how: 'in' | 'out' | 'morph' | 'none'; key: string | null; seq: number }>({ how: 'in', key: null, seq: 0 });
  function go(next: FlowPath, sel: string | null, how: 'in' | 'out' | 'morph' | 'none', key: string | null = null): void {
    flowState.path = next;
    flowState.sel = sel;
    motion = { how, key, seq: motion.seq + 1 };
  }

  function dive(key: string): void {
    if (!doc || !view) return;
    const it = view.items.find((x) => x.key === key);
    if (!it) return;
    if (it.kind === 'SECTOR') go({ sector: it.id, field: null }, null, 'in', key);
    else if (it.kind === 'FIELD') go({ sector: path.sector, field: it.index }, null, 'in', key);
    else if (it.code) router.navigate(analysisPath(doc.market, it.code));
  }

  function up(toRoot = false): void {
    if (!doc) return;
    if (path.field !== null && !toRoot) {
      go({ sector: path.sector, field: null }, `F:${path.field}`, 'out', `F:${path.field}`);
    } else if (path.sector !== null) {
      const key = `S:${path.sector}`;
      go(ROOT, key, 'out', key);
    }
  }

  function crumbTo(level: 'MARKET' | 'SECTOR'): void {
    if (level === 'MARKET') up(true);
    else up(false);
  }

  function select(key: string | null): void {
    flowState.sel = key;
  }

  function setMarket(m: AtlasMarket): void {
    if (m === market) return;
    atlasSelection.market = m;
    flowState.peek = null;
    flowState.relCenter = null;
    go(ROOT, null, 'in');
  }

  // Esc = 위로(입력 칸 밖에서).
  function onKey(e: KeyboardEvent): void {
    if (e.key !== 'Escape' || flowState.view !== 'flow') return;
    const t = e.target as HTMLElement | null;
    if (t?.closest('input, textarea, [role=dialog]')) return;
    if (path.sector === null) return;
    e.preventDefault();
    up();
  }

  // 검색 — 종목 → 그 종목의 분야로 들어가 선택.
  let query = $state('');
  const hits = $derived(doc && query.trim() ? findRows(doc, query, 10) : []);
  function pick(row: number): void {
    if (!doc) return;
    const r = doc.rows[row];
    flowState.view = 'flow';
    go(pathOfRow(doc, row), `I:${r.code}`, 'none');
    query = '';
  }

  // 경로 줄 — 단계마다 부모 대비(서버 조각).
  const crumbs = $derived.by(() => {
    if (!doc) return [];
    const d = decomposition(doc, { sector: path.sector, field: path.field, row: null }, win);
    const out: { level: 'MARKET' | 'SECTOR' | 'FIELD'; name: string; value: number | null; unit: '%' | '%p' }[] = [{ level: 'MARKET', name: `${WORD[doc.market]} 전체`, value: d.rows[0]?.value ?? null, unit: '%' }];
    if (path.sector !== null) out.push({ level: 'SECTOR', name: doc.sectors.find((s) => s.id === path.sector)?.name ?? path.sector, value: d.rows[1]?.value ?? null, unit: '%p' });
    if (path.field !== null) out.push({ level: 'FIELD', name: doc.fields[path.field]?.name ?? '', value: d.rows[2]?.value ?? null, unit: '%p' });
    return out;
  });

  const selItem = $derived(view && flowState.sel ? (view.items.find((x) => x.key === flowState.sel) ?? null) : null);

  function tipFor(key: string) {
    if (!view || !doc) return null;
    const it = view.items.find((x) => x.key === key);
    if (!it) return null;
    const { x, y } = coords(it, axes);
    const q = quadrantOf(x, y);
    const tone = (v: number | null) => (v === null ? 'muted' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : '');
    const lines: [string, string, string?][] = [];
    lines.push([`${axes.long}세션 ${view.parent.name} 대비`, pctText(x, '%p') ?? (valueAt(it, axes.long)?.blank ?? '값 없음'), tone(x)]);
    lines.push([`${axes.short}세션 ${view.parent.name} 대비`, pctText(y, '%p') ?? (valueAt(it, axes.short)?.blank ?? '값 없음'), tone(y)]);
    const w = valueAt(it, win);
    lines.push([`${win}세션 등락`, pctText(w?.ret ?? null) ?? '값 없음', tone(w?.ret ?? null)]);
    if (it.shareBp !== null) lines.push([`${view.parent.name} 안 비중`, shareText(it.shareBp) ?? '없음']);
    lines.push([it.kind === 'INSTRUMENT' ? '시총' : '시총 합', mcapText(it.mcap, doc.mcap_unit) ?? '없음']);
    if (w?.rank) lines.push([`${win}세션 순위`, `${w.rank.rank} / ${w.rank.of}`]);
    if (q) lines.push(['사분면', quadrantWords(q, axes).name, 'muted']);
    return { title: it.code ? `${it.name} ${it.code}` : it.name, lines };
  }

  function diveLabel(key: string): string | null {
    const it = view?.items.find((x) => x.key === key);
    if (!it) return null;
    return it.kind === 'SECTOR' ? '분야 보기' : it.kind === 'FIELD' ? '종목 보기' : '종목분석';
  }

  const TABS: { id: FlowView; label: string }[] = [
    { id: 'flow', label: '흐름 지도' },
    { id: 'bridge', label: '여러 섹터에 걸친 종목' },
    { id: 'rel', label: '공급·경쟁 관계' },
  ];
</script>

<svelte:window onkeydown={onKey} />

<div class="flow">
  {#if !doc && gState.kind === 'error'}
    <ErrorState error={gState.error} retryAt={gState.retryAt} pending={false} />
  {:else if !doc || !view || !build || !summary}
    <div class="sk"><SkLines lines={10} /></div>
  {:else}
    <!-- 경로(흐름 요약) + 조작 -->
    <div class="pathrow">
      <nav class="path" aria-label="탐색 경로">
        {#each crumbs as c, i (c.level)}
          {#if i > 0}<span class="sep" aria-hidden="true">›</span>{/if}
          {#if i < crumbs.length - 1}
            <button type="button" class="crumb" onclick={() => crumbTo(c.level as 'MARKET' | 'SECTOR')}>
              <span class="nm">{c.name}</span> <span class="v tnum tone-{c.value === null ? 'none' : c.value >= 0 ? 'up' : 'down'}">{pctText(c.value, c.unit) ?? '—'}</span>
            </button>
          {:else}
            <span class="crumb here" aria-current="page"><span class="nm">{c.name}</span> <span class="v tnum tone-{c.value === null ? 'none' : c.value >= 0 ? 'up' : 'down'}">{pctText(c.value, c.unit) ?? '—'}</span></span>
          {/if}
        {/each}
        {#if selItem}
          {@const sv = valueAt(selItem, win)?.vs ?? null}
          <span class="sep" aria-hidden="true">›</span>
          <span class="crumb pick"><span class="nm">{selItem.name}</span> <span class="v tnum tone-{sv === null ? 'none' : sv >= 0 ? 'up' : 'down'}">{pctText(sv, '%p') ?? '—'}</span></span>
        {/if}
      </nav>
      <div class="controls">
        <Segmented label="시장" options={MARKETS} value={market} onchange={setMarket} />
        <Segmented label="색·순위 창" options={windows.map((w) => ({ id: String(w), label: `${w}세션` }))} value={String(win)} onchange={(v) => (flowState.window = Number(v))} />
        <label class="search">
          <span class="sr">종목 찾기</span>
          <input type="search" placeholder="종목 찾기(이름·코드)" bind:value={query} autocomplete="off" />
          {#if query.trim()}
            <ul class="hits">
              {#each hits as i (doc.rows[i].code)}
                <li><button type="button" onclick={() => pick(i)}>{doc.rows[i].name} <span class="mono">{doc.rows[i].code}</span> <span class="dim">{doc.fields[doc.rows[i].field]?.name ?? ''}</span></button></li>
              {:else}
                <li class="dim">이 지도에 없음</li>
              {/each}
            </ul>
          {/if}
        </label>
      </div>
    </div>

    <!-- 요약(맨 위) — 서버 값만 -->
    {@const pw = view.parentWindows.find((w) => w.window === win)}
    <p class="summary">
      <b>{view.parent.name}</b> {win}세션 <span class="tnum tone-{pw?.ret === null || pw?.ret === undefined ? 'none' : pw.ret >= 0 ? 'up' : 'down'}" use:tip={pw?.blank ?? null}>{pctText(pw?.ret ?? null) ?? '값 없음'}</span>
      · {KIND_WORD[view.level]} {view.items.length.toLocaleString('ko-KR')}개 중 선도 <b>{summary.counts.LEAD}</b> · 개선 <b>{summary.counts.IMPR}</b> · 약화 <b>{summary.counts.WEAK}</b> · 침체 <b>{summary.counts.LAG}</b>{summary.unknown ? ` · 값 없음 ${summary.unknown}` : ''}.
      {#if summary.best && summary.worst}
        {@const b = valueAt(summary.best, axes.long)?.vs ?? null}
        {@const w = valueAt(summary.worst, axes.long)?.vs ?? null}
        {axes.long}세션 기준보다 가장 강한 {KIND_WORD[view.level]}는 <b>{summary.best.name}</b> <span class="tnum tone-{(b ?? 0) >= 0 ? 'up' : 'down'}">{pctText(b, '%p')}</span>, 가장 약한 쪽은 <b>{summary.worst.name}</b> <span class="tnum tone-{(w ?? 0) >= 0 ? 'up' : 'down'}">{pctText(w, '%p')}</span>.
      {/if}
    </p>
    {#if map}
      {@const lake = map.bot.lake}
      <p class="counts">
        {WORD[doc.market]} {doc.counts.instruments.toLocaleString('ko-KR')}종목 · 분야 {doc.counts.fields} · 분류 있음 {doc.counts.in_fields.toLocaleString('ko-KR')}{doc.counts.unassigned ? ` · 분류 없음 ${doc.counts.unassigned.toLocaleString('ko-KR')}(지도 밖)` : ''} · 시총 있음 {map.counts.mcap_known.toLocaleString('ko-KR')} · 봇 레이크 일봉 {lake.nodes_with_bars.toLocaleString('ko-KR')}종목{map.bot.bound_count > 0 ? ` · 배포 종목 ${map.bot.bound_count}` : ''}{map.bot.candidate_count > 0 ? ` · 열린 후보 ${map.bot.candidate_count}` : ''}{map.bot.held_count > 0 ? ` · 보유 ${map.bot.held_count}` : ''}
      </p>
    {/if}
    {#if note}<p class="note">{note}</p>{/if}

    <div class="work">
      <section class="stage" aria-label="흐름 지도">
        <div class="tabs" role="tablist" aria-label="보기">
          {#each TABS as t (t.id)}
            <button type="button" role="tab" aria-selected={flowState.view === t.id} onclick={() => (flowState.view = t.id)}>
              {t.label}{#if t.id === 'bridge'}<span class="cnt tnum">{bridges.length}</span>{/if}
            </button>
          {/each}
        </div>
        <div class="views">
          <div class="pane" class:off={flowState.view !== 'flow'}>
            <FlowCanvas scene={build.scene} {motion} sel={flowState.sel} {order} {tipFor} {diveLabel} onselect={select} ondive={dive} />
          </div>
          {#if flowState.view === 'bridge'}
            <div class="pane over"><BridgeView {doc} {path} rows={bridges} window={win} onpeek={(c) => (flowState.peek = c)} onopen={(row) => { flowState.view = 'flow'; go(pathOfRow(doc, row), `I:${doc.rows[row].code}`, 'none'); }} /></div>
          {:else if flowState.view === 'rel'}
            <div class="pane over"><RelView {doc} {path} window={win} onpeek={(c) => (flowState.peek = c)} onopen={(row) => { flowState.view = 'flow'; go(pathOfRow(doc, row), `I:${doc.rows[row].code}`, 'none'); }} /></div>
          {/if}
        </div>

        {#if flowState.view === 'flow'}
          <div class="under">
            {#if build.hidden > 0}<p class="dim">그림에는 시총 큰 {build.scene.items.length + build.unplaced.length}종목 — 나머지 {build.hidden.toLocaleString('ko-KR')}종목은 오른쪽 순위 목록에 있다.</p>{/if}
            {#if build.unplaced.length}
              <p class="dim" use:tip={build.unplaced.map((u) => `${u.name}: ${valueAt(u, axes.short)?.blank ?? valueAt(u, axes.long)?.blank ?? '창 값 없음'}`).join('\n')}>창 값이 없어 그림에 못 올림 {build.unplaced.length} — {build.unplaced.slice(0, 6).map((u) => u.name).join(', ')}{build.unplaced.length > 6 ? ' 외' : ''}</p>
            {/if}
            <ContractGap field="꼬리·지난 시점 재생·사분면 체류 일수" reason="부모 대비 상대 추세·추세 변화 일별 시계열 생산자 없음(plan/UI.md §21.3 A)" compact />
            {#if !windows.includes(5)}<ContractGap field="5세션 창" reason="서버 창이 20·60세션뿐(§21.3 E 이전 서버)" compact />{/if}
            {#if view.level !== 'FIELD' && doc.share_coverage === null}<ContractGap field="{view.parent.name} 안 비중 %" reason="섹터·분야 단계 share_of_parent_bp 를 싣지 않는 이전 서버(§21.3 I) — 원 넓이는 서버 시총 합" compact />{/if}
            <p class="legend">
              <span><i class="up"></i>{win}세션 부모보다 더 오름</span><span><i class="down"></i>덜 오름</span><span>원 넓이 = 시총{view.level === 'FIELD' ? '' : ' 합'}</span>
              {#if view.level === 'FIELD'}<span>점선 고리 = 봇이 지금 다루는 종목(열린 후보·보유)</span><span>원 둘레 작은 점 = 섹터 ETF 로 걸친 다른 섹터 수</span>{/if}<span>▶ = 그림 범위 밖(값은 말풍선·순위에)</span>
              <span>한 번 누름 = 선택 · 다시 누름·→ = {view.level === 'FIELD' ? '종목분석' : '안으로'} · Esc = 위로</span>
            </p>
          </div>
        {/if}

        <div class="sources">
          <p>
            기준일 {doc.as_of ?? '없음'} · 기준 종목 {doc.benchmark?.name ?? doc.benchmark?.instrument_id ?? '없음'}
            {#each doc.windows as w (w.window)} · {w.window}세션 시작 {w.base_date ?? '없음'}{/each}
            {#if gState.env} · 생성 {kstStamp(gState.env.generated_at, now.ms)}{/if}
          </p>
          {#if map}
            <p class="dim">
              {#each map.sources_as_of as s (s.source)}<span use:tip={s.blank_reason ?? (s.fetched_at ? `받은 시각 ${s.fetched_at}` : null)}>{s.source} {s.as_of ?? '기준일 없음'}</span> · {/each}
              러너 원천 {say('runtimeSource', map.bot.runtime_source?.status ?? null, '모름')}{map.bot.runtime_source?.blank_reason ? ` — ${map.bot.runtime_source.blank_reason}` : ''}
              {#if map.row_defects.length}<span use:tip={map.row_defects.map((r) => `${r.code}: ${r.reason}`).join('\n')}> · 형식 결함 행 {map.row_defects.length}건(지도에 싣지 않음)</span>{/if}
            </p>
          {/if}
          <p class="dim">상대강도 — {doc.rs_desk ?? '데스크 관측(서버 문장 없음)'}. x = {axes.long}세션 부모 대비 %p, y = {axes.short}세션 부모 대비 %p(둘 다 서버 값), 가운데 십자 = 부모. 사분면은 두 값의 부호 정의일 뿐이다.</p>
          {#each doc.gaps as g (g.field)}
            <ContractGap field={g.field === 'day_change' ? '오늘 등락' : g.field === 'business_relations' ? '사업 관계' : g.field === 'market_transmission' ? '전파 강도' : g.field === 'theme_exposure' ? '테마 노출' : g.field === 'instrument_capability' ? '종목별 능력 상태' : g.field} reason={g.reason} compact />
          {/each}
        </div>
      </section>

      <aside class="ladder-col">
        <Ladder {view} items={sorted} {axes} window={win} sel={flowState.sel} sort={flowState.sort} mcapUnit={doc.mcap_unit} {botCodes} onsort={(s) => (flowState.sort = s)} onselect={select} ondive={dive} />
      </aside>
    </div>

    {#if doc.rs_runner}<RunnerSectors block={doc.rs_runner} />{/if}

    <Detail {doc} {map} {path} {view} {axes} window={win} sel={flowState.view === 'flow' ? selItem : null} peek={flowState.view === 'flow' ? null : flowState.peek} onjump={(p, key) => { flowState.view = 'flow'; go(p, key, 'none'); }} />
  {/if}
</div>

<style>
  .flow {
    display: grid;
    gap: var(--sp-12);
    min-width: 0;
  }

  .sk {
    padding: 8px 0;
  }

  .pathrow {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 20px;
  }

  .path {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 6px;
    min-width: 0;
  }

  .crumb {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    padding: 2px 4px;
    border-radius: var(--r-chip);
    color: var(--ink2);
    font-size: var(--fs-16);
  }

  button.crumb:hover .nm {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 4px;
  }

  .crumb.here .nm {
    font-size: var(--fs-24);
    font-weight: 700;
    color: var(--ink);
    letter-spacing: -0.02em;
  }

  .crumb.pick .nm {
    color: var(--accent);
    font-weight: 600;
  }

  .crumb .v {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .sep {
    color: var(--line2);
  }

  .controls {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
  }

  .search {
    position: relative;
  }

  .search input {
    height: 34px;
    width: 220px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
    font-size: var(--fs-14);
  }

  .hits {
    position: absolute;
    top: 38px;
    right: 0;
    z-index: 5;
    width: 300px;
    margin: 0;
    padding: 4px;
    list-style: none;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    box-shadow: var(--shadow-overlay);
  }

  .hits button {
    width: 100%;
    text-align: left;
    padding: 6px 8px;
    border-radius: var(--r-chip);
    color: var(--ink);
    font-size: var(--fs-13);
  }

  .hits button:hover {
    background: var(--s2);
  }

  .summary {
    font-size: var(--fs-15);
    color: var(--ink2);
    line-height: 1.6;
  }

  .summary b {
    color: var(--ink);
    font-weight: 600;
  }

  .counts,
  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .work {
    display: grid;
    grid-template-columns: minmax(0, 9fr) minmax(300px, 3fr);
    gap: var(--sp-24);
    align-items: start;
  }

  .stage {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .tabs {
    display: flex;
    gap: 20px;
    border-bottom: 1px solid var(--line);
    overflow-x: auto;
    scrollbar-width: none;
  }

  .tabs button {
    position: relative;
    height: 36px;
    font-size: var(--fs-14);
    color: var(--ink3);
    white-space: nowrap;
  }

  .tabs button[aria-selected='true'] {
    color: var(--ink);
    font-weight: 600;
  }

  .tabs button[aria-selected='true']::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    bottom: -1px;
    height: 2px;
    background: var(--ink);
  }

  .cnt {
    margin-left: 5px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .views {
    position: relative;
    height: clamp(440px, calc(100vh - 360px), 660px);
  }

  .pane {
    position: absolute;
    inset: 0;
  }

  .pane.off {
    visibility: hidden;
  }

  .pane.over {
    background: var(--bg);
    overflow: auto;
  }

  .under,
  .sources {
    display: grid;
    gap: 2px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin-top: 4px;
  }

  .legend i {
    display: inline-block;
    width: 9px;
    height: 9px;
    margin-right: 5px;
    border-radius: 50%;
    vertical-align: -1px;
  }

  .legend i.up {
    background: var(--up);
  }

  .legend i.down {
    background: var(--down);
  }

  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .tone-up {
    color: var(--up);
  }

  .tone-down {
    color: var(--down);
  }

  .tone-none {
    color: var(--ink3);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  @media (max-width: 1100px) {
    .work {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (max-width: 760px) {
    .views {
      height: min(112vw, 560px);
    }

    .search input {
      width: 100%;
    }

    .search {
      flex: 1 1 100%;
    }

    .crumb.here .nm {
      font-size: var(--fs-20);
    }
  }
</style>
