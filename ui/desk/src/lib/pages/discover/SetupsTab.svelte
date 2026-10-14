<script lang="ts">
  /**
   * 시장 후보 · 셋업(plan/UI.md §5.3 셋업 — 화면 명세 승인 2026-10-11 · STR-31 §6 `ui.setup_screen.v1`, 요청 때 읽음).
   * 질문: 지금 어떤 종목이 어떤 셋업으로 진입선 가까이 와 있고, 러너는 그중 무엇을 쥐고 있나?
   * - 맨 위 한 줄 = 서버 facets 건수(원형별 · 버킷별 · 러너 보유) 그대로 — 화면이 세지 않는다.
   * - 거름 넷(셋업 · 타이밍 · 원형 · 버킷)은 서버가 건다. 표 순서 = 서버(자본 순위 → 근접 점수), 화면은 다시 매기지 않는다.
   * - 행 → 종목분석 차트(셋업 겹침 켬, 그 셋업 강조 — `setupFocus`), 러너 후보 → 그 후보 서랍(P-02, 후보 탭 러너 발굴과 같은 카드).
   *   박스 없는 무채색 표, 코드는 용어집 문장(말줄임 없음).
   */
  import type { DetailRequest } from '../../data/scenarioRequest';
  import type { DiscoverMarket } from '../../data/discover';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { setupFocus } from '../analysis/setupFocus.svelte';
  import { BEFORE_ENTRY, STOP_LINES } from '../auto/stopLadder';
  import Section from '../auto/Section.svelte';
  import { DetailQuery } from './detail.svelte';
  import { FILTERS, NO_FILTERS, activeFilters, analysisHref, filterOptions, rowView, runnerSourceLine, runnerTarget, summaryLine, type FilterKey, type Filters } from './setupScreen';
  import type { SetupScreenRow } from '../../data/setups';

  type SetupsRequest = Extract<DetailRequest, { kind: 'setups' }>;

  let market = $state<DiscoverMarket>('KR');
  let filters = $state<Filters>({ ...NO_FILTERS });
  const q = new DetailQuery<SetupsRequest>();
  const req = $derived<SetupsRequest>({ kind: 'setups', market, ...filters });
  $effect(() => q.set(req));

  const env = $derived(q.state.env);
  const data = $derived(env?.data.market === market ? env.data : null);
  const summary = $derived(data ? summaryLine(data) : null);
  const active = $derived(activeFilters(filters));
  const runnerLine = $derived(data ? runnerSourceLine(data) : null);
  const rankGap = $derived(data?.gaps.filter((g) => g.field === 'capital_rank').map((g) => g.reason).join('\n') || null);
  const meta = $derived.by(() => {
    if (!data) return null;
    const parts = [data.as_of ? `판정 세션 ${data.as_of}` : '판정 세션 없음', data.source.run_ts ? `스캔 ${kstStamp(data.source.run_ts, now.minute)}` : '스캔 시각 없음', data.rule_version ? `규칙 ${data.rule_version}` : null, data.screen_rule ? `화면 ${data.screen_rule}` : null].filter(Boolean);
    return { tone: 'muted' as const, text: parts.join(' · ') };
  });

  function setMarket(m: DiscoverMarket) {
    market = m;
    filters = { ...NO_FILTERS };
  }

  function setFilter(key: FilterKey, value: string) {
    filters = { ...filters, [key]: value || null };
  }

  /** 행 이름을 그냥 눌렀을 때(새 탭·새 창이 아니면) — 차트가 그 셋업을 강조하도록 넘긴다. 이동은 앱 안 링크가 한다. */
  function focusRow(event: MouseEvent, r: SetupScreenRow) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || !r.symbol) return;
    setupFocus.set(market, r.symbol, r);
  }

  function openRunner(event: MouseEvent, r: SetupScreenRow) {
    const target = runnerTarget(r);
    if (target) overlays.open('drawer', target, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

<Section id="setups" title="셋업" {meta}>
  <div class="bar">
    <Segmented
      label="시장"
      options={[
        { id: 'KR', label: '국장' },
        { id: 'US', label: '미장' },
      ]}
      value={market}
      onchange={(m: DiscoverMarket) => setMarket(m)}
    />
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

  {#if q.state.error && !data}
    <ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />
  {:else if !data}
    <SkLines lines={4} />
  {:else}
    {#if summary}<p class="summary">{summary}</p>{/if}
    {#if runnerLine}<p class="blank">{runnerLine}</p>{/if}
    {#if data.rows.length === 0}
      {#if active}
        <p class="blank">조건에 맞는 셋업 없음 — 거름: {active}</p>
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
              <th scope="col">원형 · 플레이북</th>
              <th scope="col">버킷</th>
              <th scope="col" class="num" use:tip={`윗줄 = 검색식 값(레이크) · 아랫줄 = 러너 시나리오 값(틱 반올림), 다른 칸은 굵게
${STOP_LINES.X.name}: ${STOP_LINES.X.note}
${STOP_LINES.H.name}: ${STOP_LINES.H.note}
${BEFORE_ENTRY}`}>진입 E / 무효선 X / 하드 손절 H</th>
              <th scope="col" class="num">진입선까지</th>
              <th scope="col" class="num">자본 순위</th>
              <th scope="col">러너</th>
            </tr>
          </thead>
          <tbody>
            {#each data.rows as r (rowView(r).key)}
              {@const v = rowView(r)}
              {@const href = analysisHref(market, r)}
              <tr>
                <td>
                  {#if href}<a href={router.href(href)} class="nm" onclick={(e) => focusRow(e, r)}>{v.name}</a>{:else}<span class="nm">{v.name}</span>{/if}
                  {#if v.code}<span class="code mono">{v.code}</span>{/if}
                </td>
                <td><span class="setup">{v.setup}</span><span class="sub">{v.timing}</span></td>
                <td>{v.kind}</td>
                <td>{v.bucket}</td>
                <td class="num tnum">
                  {v.levels}
                  {#if v.runnerLevels?.length}
                    <span class="sub">러너 {#each v.runnerLevels as l, i (l.tag)}{i ? ' / ' : ''}{#if l.differs}<b class="diff" use:tip={`러너 ${l.tag} ${l.text} — 검색식 ${l.scan}과 다름(러너 시나리오는 틱 반올림 값)`}>{l.text}</b>{:else}{l.text}{/if}{/each}</span>
                  {:else if v.runnerLevelsBlank}
                    <span class="sub">{v.runnerLevelsBlank}</span>
                  {/if}
                </td>
                <td class="num tnum">{v.dist}</td>
                <td class="num tnum" use:tip={r.capital_rank === null ? rankGap : null}>{v.rank}</td>
                <td>
                  {#if v.gateLine}
                    <span class="gate" use:tip={v.excludedTip}>{v.gateLine}</span>
                  {/if}
                  {#if v.runner}
                    <button type="button" class="link" onclick={(e) => openRunner(e, r)}>{v.runner}</button>
                  {:else if !v.gateLine}
                    <span class="dim" use:tip={v.excludedTip}>—</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#each data.gaps as g (g.field + g.reason)}<p class="blank">{g.reason}</p>{/each}
    {/if}
  {/if}
</Section>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin-bottom: 12px;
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

  .summary {
    margin-bottom: 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .blank {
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

  .dim {
    color: var(--ink3);
  }

  .gate {
    display: block;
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

  .link:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
</style>
