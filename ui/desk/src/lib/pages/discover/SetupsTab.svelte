<script lang="ts">
  /**
   * 시장 후보 · 셋업(plan/UI.md §5.3 셋업 — STR-31 §6 `ui.setup_screen.v1` + DESK-1018 §3.7 러너 목록 `ui.lists.v1`). 정민님 2026-10-20 00:50
   * 승인: 옛 후보 · 워치 탭을 이 한 표로 — 셋업에서 워치 · 후보 · 보유까지 한 흐름.
   * - 맨 위 칩 `전체 · 워치 · 후보 · 보유`(표의 행을 상태별로 센 수) — 기본은 후보 + 워치(둘 다 0 이면 전체), 주소 `?s=`.
   * - 상태는 서버 칸으로만(`setupsFlow.ts`): 러너 진입 ACTIVE = 보유, 러너 후보가 든 목록 블록 = 후보 · 워치, 목록 밖 러너의 열린 후보
   *   (`ui.discover.v1` runner — 발견 · 관찰 · 셋업 준비) = 후보(칸 말 = 그 레인 이름, 리드 10-20), 그 밖 = 셋업만.
   *   셋업 표에 없는 목록 행 · 열린 후보도 제 상태로 같은 표에 든다(셋업 칸은 빈칸 + 까닭, 계약 공백 등록).
   * - 거름 넷(셋업 · 타이밍 · 원형 · 버킷)은 서버가 건다. 정렬 = 보유 → 후보 → 워치 → 셋업만, 같은 상태 안은 서버 순서.
   * - 행 → 종목분석 차트(셋업 겹침 켬, 그 셋업 강조 — `setupFocus`), 러너 진입 상태 → 그 후보 서랍(P-02).
   *   박스 없는 무채색 표, 코드는 용어집 문장(말줄임 없음). 폰(≤760px)은 칩이 가로로 밀리고 표가 행 목록이 된다.
   * - 2026-10-21 정보구조 v2: 자동매매 › 셋업의 '셋업 보드' — 시장(국장 · 미장)은 페이지 맨 위 한 곳(AutoPage)이 정한다(이 표는 따른다).
   *   자본 순위 칸은 서버가 값을 싣는 행이 있을 때만(오늘 밤 미전송 — 화면이 순위를 만들지 않고, 빈 까닭은 표 아래 서버 공백 줄).
   */
  import { untrack } from 'svelte';
  import type { DetailRequest } from '../../data/scenarioRequest';
  import type { DiscoverMarket } from '../../data/discover';
  import { demandTopics, desk, exposeLive } from '../../data/client.svelte';
  import { reasonText } from '../../blank';
  import { currentError } from '../../data/protocol';
  import { droppedToday, type ListMove } from '../../data/lists';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { setupFocus } from '../analysis/setupFocus.svelte';
  import { BEFORE_ENTRY, STOP_LINES } from '../auto/stopLadder';
  import Section from '../auto/Section.svelte';
  import { DetailQuery } from './detail.svelte';
  import { listsQuery } from './listsQuery.svelte';
  import { FILTERS, NO_FILTERS, activeFilters, filterOptions, runnerSourceLine, summaryLine, type FilterKey, type Filters } from './setupScreen';
  import {
    CHIPS,
    CHIP_LABEL,
    HELD_GAP,
    LIST_ONLY_SETUP_GAP,
    allCountText,
    chipCounts,
    chipsFromParam,
    chipsParam,
    defaultChips,
    filterByChips,
    flowTarget,
    flowView,
    mergeRows,
    pressChip,
    sortRows,
    type Chip,
    type FlowRow,
  } from './setupsFlow';
  import { discoverState as st } from './state.svelte';

  type SetupsRequest = Extract<DetailRequest, { kind: 'setups' }>;

  st.fromUrl();
  // 이미 이 탭에 있는데 다른 칩 · 시장 주소로 오면(브리핑 "전체 →" 등) 그 칩 · 시장으로.
  $effect(() => {
    void router.route;
    untrack(() => {
      const c = chipsFromParam(new URLSearchParams(location.search).get('s'));
      if (c) chosen = c;
      st.fromUrl();
    });
  });
  const market = $derived<DiscoverMarket>(st.market);
  let filters = $state<Filters>({ ...NO_FILTERS });
  /** 고른 칩 — 주소 `?s=` 또는 누른 칩. null = 기본 칩(후보 + 워치, 둘 다 0 이면 전체). */
  let chosen = $state<Chip[] | null>(typeof location === 'undefined' ? null : chipsFromParam(new URLSearchParams(location.search).get('s')));

  const q = new DetailQuery<SetupsRequest>();
  const req = $derived<SetupsRequest>({ kind: 'setups', market, ...filters });
  $effect(() => q.set(req));
  // 추적 밖에서 — 목록 조회의 받는 중 표지 쓰기가 이 효과를 다시 깨우지 않게(효과는 시장에만 묶인다).
  $effect(() => {
    const m = market;
    return untrack(() => listsQuery.follow(m));
  });

  const env = $derived(q.state.env);
  const data = $derived(env?.data.market === market ? env.data : null);
  const lists = $derived(listsQuery.env[market]?.data ?? null);
  const listsError = $derived(listsQuery.error[market]);
  // 러너의 열린 후보(발견 · 관찰 · 셋업 준비 — 리드 10-20: 열린 러너 후보는 모두 후보) — 그 시장 발굴 주제(`ui.discover.v1`).
  $effect(() => demandTopics(`discover-${market}`, [market === 'KR' ? 'discoverKr' : 'discoverUs']));
  const openTopic = $derived(market === 'KR' ? desk.discoverKr : desk.discoverUs);
  const openRows = $derived(openTopic.env?.data.market === market ? openTopic.env.data.runner.rows : null);
  /** 열린 후보를 못 받은 까닭 — 받는 중이면 null. */
  const openBlank = $derived.by(() => {
    const r = openTopic.env?.data.runner;
    if (r && r.rows === null) return reasonText(r.blank_reason ?? r.runtime_source.blank_reason, r.runtime_source.status);
    const err = currentError(openTopic);
    if (!openTopic.env && err) return `러너 열린 후보를 받지 못함 — ${err.message}`;
    return null;
  });
  const openSettled = $derived(openTopic.env !== null || currentError(openTopic) !== null);
  const summary = $derived(data ? summaryLine(data) : null);
  const active = $derived(activeFilters(filters));
  const runnerLine = $derived(data ? runnerSourceLine(data) : null);
  const rankGap = $derived(data?.gaps.filter((g) => g.field === 'capital_rank').map((g) => g.reason).join('\n') || null);
  /** 자본 순위 칸 — 서버가 순위를 실은 행이 하나라도 있을 때만 연다(없으면 칸 없이 서버 공백 줄만). */
  const rankServed = $derived(data?.rows.some((r) => r.capital_rank !== null) ?? false);
  const meta = $derived.by(() => {
    if (!data) return null;
    const parts = [
      data.as_of ? `판정 세션 ${data.as_of}` : '판정 세션 없음',
      data.source.run_ts ? `스캔 ${kstStamp(data.source.run_ts, now.minute)}` : '스캔 시각 없음',
      lists?.as_of ? `러너 게시 ${kstStamp(lists.as_of, now.minute)}` : null,
      data.rule_version ? `규칙 ${data.rule_version}` : null,
      data.screen_rule ? `화면 ${data.screen_rule}` : null,
    ].filter(Boolean);
    return { tone: 'muted' as const, text: parts.join(' · ') };
  });

  /** 러너 목록을 못 읽은 행의 칸 말 — 받는 중 · 읽지 못함(서버 사유). */
  const unread = $derived.by(() => {
    if (listsError) return { label: '목록 읽지 못함', tip: listsError };
    if (openBlank) return { label: '목록 읽지 못함', tip: openBlank };
    const nullBlock = lists ? [lists.candidate, lists.watch].find((b) => b.items === null) : undefined;
    if (nullBlock) return { label: '목록 읽지 못함', tip: nullBlock.blank_reason };
    return { label: '목록 받는 중', tip: null };
  });

  const merged = $derived<FlowRow[]>(data ? sortRows(mergeRows(data, lists, openRows, !active)) : []);
  const counts = $derived(chipCounts(merged));
  const chips = $derived<Chip[]>(chosen ?? defaultChips(counts));
  /** 기본 칩은 러너 목록 답(또는 그 오류)이 온 뒤에 정한다 — 셋업 표만 먼저 오면 전체로 그렸다가 후보 + 워치로 접히지 않게. */
  const settled = $derived(chosen !== null || ((lists !== null || listsError !== null) && openSettled));
  const shown = $derived(filterByChips(merged, chips).map((r) => flowView(r, market, unread)));
  const listOnly = $derived(merged.some((r) => r.screen === null));
  /** 오늘 목록에서 빠진 종목(서버 이동 사유) — 그 목록 칩을 볼 때만 회색 줄로. */
  const dropped = $derived.by(() => {
    if (active || !lists?.moves || (!chips.includes('ALL') && !chips.includes('WATCH') && !chips.includes('CANDIDATE'))) return [];
    const out: ListMove[] = [];
    if ((chips.includes('ALL') || chips.includes('CANDIDATE')) && lists.candidate.items) out.push(...droppedToday(lists.moves, 'CANDIDATE', lists.candidate.items));
    if ((chips.includes('ALL') || chips.includes('WATCH')) && lists.watch.items) out.push(...droppedToday(lists.moves, 'WATCH', lists.watch.items));
    return out;
  });

  // 보이는 러너 목록 종목을 수집기가 오늘 분봉으로 받게 알린다(수요 알림만 — 판정 · 주문과 무관, 관심 탭과 같은 길).
  $effect(() => {
    const symbols = [...(lists?.candidate.items ?? []), ...(lists?.watch.items ?? [])].flatMap((r) => (r.symbol ? [r.symbol] : []));
    if (!symbols.length) return;
    return exposeLive('LIST', symbols.map((symbol) => ({ market, symbol })));
  });

  function setFilter(key: FilterKey, value: string) {
    filters = { ...filters, [key]: value || null };
  }

  /** 칩 — 고른 것을 주소 `?s=` 에 남긴다(히스토리를 늘리지 않음, 다른 쿼리는 그대로). */
  function press(c: Chip) {
    chosen = pressChip(chips, c);
    const params = new URLSearchParams(location.search);
    params.set('s', chipsParam(chosen));
    history.replaceState(history.state, '', `${location.pathname}?${params}`);
  }

  /** 행 이름을 그냥 눌렀을 때(새 탭·새 창이 아니면) — 차트가 그 셋업을 강조하도록 넘긴다. 이동은 앱 안 링크가 한다. */
  function focusRow(event: MouseEvent, r: FlowRow) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || !r.screen?.symbol) return;
    setupFocus.set(market, r.screen.symbol, r.screen);
  }

  function openRunner(event: MouseEvent, id: string | null) {
    const target = flowTarget({ candidateId: id });
    if (target) overlays.open('drawer', target, { returnFocus: event.currentTarget as HTMLElement });
  }

  const rowOf = (key: string) => merged.find((r) => r.key === key)!;
  const chipCount = (c: Chip) => (c === 'ALL' ? allCountText(counts.ALL, data?.rows_total_count ?? null) : String(counts[c]));
  const chipTip = (c: Chip) => (c === 'ALL' && data?.rows_total_count ? `서버가 셋업 표를 앞 ${data.rows.length}행으로 자름(전체 ${data.rows_total_count}행)` : (c === 'WATCH' || c === 'CANDIDATE') && listsError ? listsError : null);
</script>

<Section dense id="setups" title="셋업 보드" {meta}>
  <div class="bar">
    {#each FILTERS as f (f.key)}
      <label class="pick">
        <span class="k">{f.label}</span>
        <select value={filters[f.key] ?? ''} onchange={(e) => setFilter(f.key, e.currentTarget.value)} disabled={!data}>
          <option value="">전체</option>
          {#each data ? filterOptions(data, f.key) : [] as o (o.value)}
            <option value={o.value}>{o.label}</option>
          {/each}
        </select>
      </label>
    {/each}
  </div>

  <div class="chips" role="group" aria-label="상태">
    {#each CHIPS as c (c)}
      <button type="button" class="chip" aria-pressed={settled && chips.includes(c)} disabled={!data || !settled} onclick={() => press(c)} use:tip={chipTip(c)}>
        {CHIP_LABEL[c]} <span class="tnum">{data && settled ? chipCount(c) : '—'}</span>
      </button>
    {/each}
  </div>

  {#if q.state.error && !data}
    <ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />
  {:else if !data || !settled}
    <SkLines lines={4} />
  {:else}
    <ContractGap field={HELD_GAP.field} reason={HELD_GAP.reason} />
    {#if listOnly}<ContractGap field={LIST_ONLY_SETUP_GAP.field} reason={LIST_ONLY_SETUP_GAP.reason} />{/if}
    {#if summary}<p class="summary">{summary}</p>{/if}
    {#if runnerLine}<p class="blank">{runnerLine}</p>{/if}
    {#if listsError && lists}<p class="blank">러너 목록 새로 받지 못함(지난 답) — {listsError}</p>{/if}
    {#if shown.length === 0 && dropped.length === 0}
      {#if active}
        <p class="blank">조건에 맞는 셋업 없음 — 거름: {active}</p>
      {:else if merged.length}
        <p class="blank">{chips.map((c) => CHIP_LABEL[c]).join(' · ')} 행 없음</p>
      {:else}
        <p class="blank">{data.gaps.map((g) => g.reason).join(' · ') || '셋업 없음'}</p>
      {/if}
    {:else}
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">종목</th>
              <th scope="col">셋업</th>
              <th scope="col">상태</th>
              <th scope="col" class="num">진입선까지</th>
              <th scope="col">등급</th>
              <th scope="col">원형 · 플레이북</th>
              <th scope="col">버킷</th>
              <th scope="col" class="num" use:tip={`윗줄 = 검색식 값(레이크) · 아랫줄 = 러너 값(틱 반올림), 다른 칸은 굵게
${STOP_LINES.X.name}: ${STOP_LINES.X.note}
${STOP_LINES.H.name}: ${STOP_LINES.H.note}
${BEFORE_ENTRY}`}>진입 E / 무효선 X / 하드 손절 H</th>
              {#if rankServed}<th scope="col" class="num">자본 순위</th>{/if}
              <th scope="col">러너 관문</th>
            </tr>
          </thead>
          <tbody>
            {#each shown as v (v.key)}
              {@const s = v.screen}
              <tr>
                <td class="who">
                  {#if v.href}<a href={router.href(v.href)} class="nm" onclick={(e) => focusRow(e, rowOf(v.key))}>{v.name}</a>{:else}<span class="nm">{v.name}</span>{/if}
                  {#if v.code}<span class="code mono">{v.code}</span>{/if}
                </td>
                <td data-k="셋업"><span class="setup" use:tip={v.setupTip}>{v.setup}</span>{#if v.timing}<span class="sub">{v.timing}</span>{/if}</td>
                <td data-k="상태">
                  <span class="state" class:on={v.state !== '셋업만'} use:tip={v.stateTip}>{v.state}</span>
                  {#if v.runner}<button type="button" class="link sub" onclick={(e) => openRunner(e, v.candidateId)}>{v.runner}</button>{/if}
                </td>
                <td data-k="진입선까지" class="num tnum" use:tip={v.distTip}>{v.dist}</td>
                <td data-k="등급" use:tip={v.gradeTip}>{v.grade}</td>
                <td data-k="원형 · 플레이북" use:tip={v.kind === '—' ? v.listOnlyTip : null}>{v.kind}</td>
                <td data-k="버킷" use:tip={v.listOnlyTip}>{v.bucket}</td>
                <td data-k="E / X / H" class="num tnum">
                  {#if s}
                    {s.levels}
                    {#if s.runnerLevels?.length}
                      <span class="sub">러너 {#each s.runnerLevels as l, i (l.tag)}{i ? ' / ' : ''}{#if l.differs}<b class="diff" use:tip={`러너 ${l.tag} ${l.text} — 검색식 ${l.scan}과 다름(러너 값은 틱 반올림)`}>{l.text}</b>{:else}{l.text}{/if}{/each}</span>
                    {:else if s.runnerLevelsBlank}
                      <span class="sub">{s.runnerLevelsBlank}</span>
                    {/if}
                  {:else}
                    <span class="sub" use:tip={v.listLevelsTip}>러너 {v.listLevels}</span>
                  {/if}
                </td>
                {#if rankServed}<td data-k="자본 순위" class="num tnum" use:tip={s ? (s.rank === '—' ? rankGap : null) : v.listOnlyTip}>{s ? s.rank : '—'}</td>{/if}
                <td data-k="러너 관문">
                  {#if s?.gateLine}
                    <span class="gate" use:tip={s.excludedTip}>{s.gateLine}</span>
                  {:else}
                    <span class="dim" use:tip={s ? s.excludedTip : v.listOnlyTip}>—</span>
                  {/if}
                </td>
              </tr>
            {/each}
            {#each dropped as m (m.candidate_id)}
              <tr class="gone">
                <td class="who"><span class="nm">{m.name ?? m.symbol ?? m.instrument_id}</span><span class="code mono">{m.symbol ?? m.instrument_id}</span></td>
                <td colspan={rankServed ? 9 : 8} class="why">오늘 {kstStamp(m.at, now.minute)} {m.from_list === 'WATCH' ? '워치' : '후보'}에서 빠짐 — {m.reason}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#each data.gaps as g (g.field + g.reason)}<p class="blank">{g.reason}</p>{/each}
    {/if}
    {#if lists?.moves === null}<p class="blank">오늘 빠진 종목을 보이지 못함 — {lists.moves_blank_reason ?? '이동 기록을 읽지 못함'}</p>{/if}
    {#if lists?.row_defects.length}
      <details class="defects">
        <summary>러너 DB 에서 읽지 못한 목록 행 {lists.row_defects.length}건 제외</summary>
        <ul>{#each lists.row_defects as x, i (i)}<li>{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
      </details>
    {/if}
  {/if}
</Section>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin-bottom: 8px;
  }

  .pick {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-13);
  }

  .k {
    color: var(--ink3);
  }

  select {
    max-width: 22em;
    font: inherit;
    color: var(--ink);
    background: transparent;
    border: 0;
    border-bottom: 1px solid var(--line2);
    padding: 2px 0;
  }

  /* 상태 칩 — 박스 없이 글자 위계와 밑줄만(무채색). 고른 칩 = 진한 글자 + 밑줄. */
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 18px;
    margin-bottom: 10px;
  }

  .chip {
    padding: 4px 0;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink3);
    background: none;
    border: 0;
    border-bottom: 1px solid transparent;
    cursor: pointer;
    white-space: nowrap;
    transition:
      color var(--dur-hover) var(--ease),
      border-color var(--dur-tab) var(--ease);
  }

  .chip:hover:not(:disabled) {
    color: var(--ink2);
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-bottom-color: var(--ink);
  }

  .chip:disabled {
    cursor: default;
  }

  .chip:focus-visible {
    outline: 2px solid var(--accent);
  }

  .summary {
    margin-bottom: 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .blank,
  .defects {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .scroll {
    overflow-x: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  th {
    padding: 6px 10px 6px 0;
    text-align: left;
    font-weight: 500;
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  td {
    padding: 8px 10px 8px 0;
    vertical-align: top;
    border-bottom: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .num {
    text-align: right;
  }

  .nm {
    color: var(--ink);
  }

  .code {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .setup {
    display: block;
    color: var(--ink);
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .state {
    display: block;
    color: var(--ink3);
  }

  .state.on {
    color: var(--ink);
    font-weight: 600;
  }

  .dim {
    color: var(--ink3);
  }

  .gate {
    display: block;
    color: var(--ink3);
  }

  .gone td {
    color: var(--ink3);
  }

  /* 러너 값이 검색식과 다른 칸 — 색이 아니라 굵기(규약 ①). */
  .diff {
    font-weight: 600;
    color: var(--ink);
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .link.sub {
    font-size: var(--fs-12);
  }

  .link:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  /* 폰 — 칩은 가로로 밀고, 표는 행마다 두 칸 목록(종목 줄 위, 칸 이름은 작은 글자). */
  @media (max-width: 760px) {
    .chips {
      flex-wrap: nowrap;
      overflow-x: auto;
      scrollbar-width: none;
    }

    .scroll {
      overflow-x: visible;
    }

    table,
    tbody {
      display: block;
    }

    thead {
      display: none;
    }

    tr {
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 4px 12px;
      padding: 8px 0;
      border-bottom: 1px solid var(--line);
    }

    td {
      padding: 0;
      border-bottom: 0;
    }

    td.num {
      text-align: left;
    }

    td.who,
    td.why {
      grid-column: 1 / -1;
    }

    td[data-k]::before {
      content: attr(data-k);
      display: block;
      font-size: var(--fs-12);
      color: var(--ink3);
    }
  }
</style>
