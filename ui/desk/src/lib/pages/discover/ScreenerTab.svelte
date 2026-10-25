<script lang="ts">
  /**
   * 종목 · 종목 발굴(FIX-1021 B5 — 옛 꿀종목 4조건 표 + 회사순위 판을 한 표로, 정민님 10-21 "하나로 묶어").
   * 원천 = `ui.screener.v1` `markets.<M>.discover`: 서버가 꿀종목 스냅샷의 커널 판정(①~④, ④ = 러너와 같은 완료 일봉 판정)과
   * core 팩터 스크린 전 행을 합쳐, 그룹(꿀종목 · 실적·재무 우량 · 촉매 발생 · 팩터 상위)에 하나라도 선 종목만 근거와 함께 보낸다.
   * 화면은 판정·등급·그룹·판정 불가 요약을 만들지 않는다 — 서버 값을 옮기고, 그룹 거르기는 서버 행을 빼기만 한다.
   * 근거 칸 = 값 · 원천 · 기준일(꿀종목 스냅샷 기준일과 회사순위 거래일을 둘 다 맨 위에). 태그 edge 는 한 줄(검증 본문 = 복기·검증).
   */
  import type { DiscoverMarket, DiscoverRow, DiscoverTable } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import Section from '../auto/Section.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { discoverState as st } from './state.svelte';
  import { DetailQuery } from './detail.svelte';
  import type { DetailRequest } from '../../data/scenarioRequest';
  import { describeError } from '../../data/protocol';
  import { countText } from './view';
  import { CATALYST_LABEL, GROUP_LABEL, evidenceLines, factorLine, flagText, rowsOf, axisPairs, evidenceValue, sourceWord, conditionSummary, dateWord, topShare } from './discoverTable';

  $effect(() => demandTopics('discover-screener', ['screener']));

  const topic = $derived(desk.screener);
  const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });
  const nf3 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 3 });

  function share(value: unknown): string {
    return typeof value === 'number' && Number.isFinite(value) ? `${nf2.format(value * 100)}%` : '—';
  }

  function num(value: unknown): string {
    return typeof value === 'number' && Number.isFinite(value) ? nf3.format(value) : '—';
  }

  /** 기준일 줄의 툴팁 — 스냅샷 생산 시각 · 회사순위 거래일 · 순위 수(화면 줄에는 기준일만). */
  function asofTip(d: DiscoverTable): string | null {
    const parts: string[] = [];
    if (d.hidden_gem) parts.push(`꿀종목 스냅샷 ${d.hidden_gem.as_of_date ?? '—'} 마감 · 판정일 ${d.hidden_gem.decision_date ?? '—'}${d.hidden_gem.produced_at ? ` · 생산 ${kstStamp(d.hidden_gem.produced_at, now.minute)}` : ''}`);
    if (d.core_screen) parts.push(`회사순위 거래일 ${d.core_screen.trading_date ?? '—'} · 순위 ${countText(d.core_screen.ranked_count)}/${countText(d.core_screen.universe_count)}`);
    return parts.length ? parts.join('\n') : null;
  }

  function marketWord(m: DiscoverMarket): string {
    return m === 'KR' ? '국장' : '미장';
  }

  const GROUP_OPTIONS = [
    { id: 'all', label: '전체' },
    { id: 'HIDDEN_GEM', label: '꿀종목' },
    { id: 'QUALITY', label: '실적·재무' },
    { id: 'CATALYST', label: '촉매' },
    { id: 'FACTOR_TOP', label: '팩터 상위' },
  ] as const;
  type GroupId = (typeof GROUP_OPTIONS)[number]['id'];

  // 행마다 근거 줄이 여러 개라 30행씩(2,000행 한 번에 그리기 방지 — 10-11 감사 그대로).
  const STEP = 30;
  let group = $state<GroupId>('all');
  let limit = $state(STEP);
  let open = $state<Record<string, boolean>>({});
  let shownFor = '';
  $effect.pre(() => {
    const key = `${st.screenerMarket}|${group}`;
    if (key !== shownFor) {
      shownFor = key;
      limit = STEP;
    }
  });

  // 행은 주제 밖에서 쪽으로 받는다(서버 `rows_paged` — 1MB 주제 봉투가 국장 1,256행 중 200행만 싣던 것, 2026-10-26). 옛 서버면 주제 안 행.
  type RowsRequest = Extract<DetailRequest, { kind: 'screenerRows' }>;
  const rowsQ = new DetailQuery<RowsRequest>();
  const paged = $derived(topic.env?.data.markets[st.screenerMarket].discover?.rows_paged ?? null);
  $effect(() => rowsQ.set(paged ? { kind: 'screenerRows', market: st.screenerMarket, snapshot: paged.snapshot } : null));
  /** 이 시장의 행 — 쪽으로 받은 것(받는 중이면 null), 옛 서버면 주제 안 행. */
  function allRows(inTopic: readonly DiscoverRow[]): readonly DiscoverRow[] | null {
    if (!paged) return inTopic;
    const env = rowsQ.state.env;
    return env && env.data.market === st.screenerMarket && env.data.page.snapshot === paged.snapshot ? env.data.rows : null;
  }

  function openSymbol(e: MouseEvent, market: DiscoverMarket, r: DiscoverRow) {
    overlays.open('drawer', { type: 'symbol', market, code: r.code }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="screener">
  <div class="bar">
    <Segmented
      label="시장"
      options={[
        { id: 'KR', label: '국장' },
        { id: 'US', label: '미장' },
      ]}
      value={st.screenerMarket}
      onchange={(m) => (st.screenerMarket = m)}
    />
    <Segmented label="그룹" options={GROUP_OPTIONS} value={group} onchange={(g) => (group = g)} />
  </div>
  <TopicBody state={topic} topic="screener">
    {#snippet skeleton()}<SkLines lines={10} />{/snippet}
    {#snippet children(env)}
      {@const market = st.screenerMarket}
      {@const m = env.data.markets[market]}
      <div class="grid">
        <Section
          id="{market}-discover"
          title="{marketWord(market)} 종목 발굴"
          meta={m.discover ? { tone: 'muted', text: `${countText(m.discover.counts.rows)}종목 · 살핀 ${countText(m.discover.counts.listed)}` } : null}
        >
          {#if m.discover}
            {@const d = m.discover}
            {@const got = allRows(d.rows)}
            {@const rows = rowsOf(got ?? [], group)}
            <!-- 요약 맨 위: 그룹별 수 · 등급 · 기준일 둘 · 판정 불가 한 줄(서버 문장) -->
            <p class="line">
              {#each d.counts.groups as [k, n], i (k)}{i > 0 ? ' · ' : ''}{GROUP_LABEL[k] ?? k} {countText(n)}{/each}
              <span class="dim"> · 등급 {#each d.counts.grades as [k, n], i (k)}{i > 0 ? ' · ' : ''}{k} {countText(n)}{/each}</span>
            </p>
            <!-- 2026-10-26 정민님 폰 점검: 생산 시각 · 순위 수 · 원천 id · 파일 이름 같은 개발 글은 툴팁으로, 화면 줄은 기준일과 빠진 자료만. -->
            <p class="line dim" use:tip={asofTip(d)}>
              {#if d.hidden_gem}{dateWord(d.hidden_gem.as_of_date)} 마감 기준{:else}꿀종목 — {reasonText(d.hidden_gem_blank_reason)}{/if}
              {#if !d.core_screen} · 회사순위 — {reasonText(d.core_screen_blank_reason)}{/if}
              {#if d.chart_batch.judged_on} · 차트 {dateWord(d.chart_batch.judged_on)} 일봉{:else} · 차트 — {d.chart_batch.reason ?? d.chart_batch.status}{/if}
            </p>
            {#if d.undecided.count}
              <p class="line dim" use:tip={d.undecided.line}>
                판정 못 함 {countText(d.undecided.count)}종목{#if d.undecided.top_input_words}{' · '}가장 많이 빠진 자료 {d.undecided.top_input_words} {countText(d.undecided.top_input_count)}종목{/if}
              </p>
            {/if}
            {#if d.chart_batch.status === 'REFUSED' || d.chart_batch.failures.length}
              <p class="note warn">차트 판정 못 함 — {d.chart_batch.reason ?? ''}{d.chart_batch.failures.join(' · ')}</p>
            {/if}
            {#if d.unsupported.length || d.sources.some((x) => x.status !== 'OK') || d.rows_truncated}
              {@const bad = d.sources.filter((x) => x.status !== 'OK')}
              <p class="note">
                {#if d.rows_truncated}<span use:tip={'서버 응답 크기 상한 — 그룹 많은 순 앞 종목만 실림'}>{countText(d.rows_total_count)}종목 중 {d.rows.length}종목만 받음</span>{/if}
                {#if bad.length}{d.rows_truncated ? ' · ' : ''}<span use:tip={bad.map((x) => `${x.source_id} ${x.status ?? '—'}${x.detail ? ` (${x.detail})` : ''}`).join('\n')}>일부만 들어온 자료 {[...new Set(bad.map((x) => sourceWord(x.source_id)))].join(' · ')}</span>{/if}
                {#if d.unsupported.length}{d.rows_truncated || bad.length ? ' · ' : ''}<span use:tip={d.unsupported.map(([k, why]) => `${k}: ${why}`).join('\n')}>자료 없는 조건 {d.unsupported.length}개</span>{/if}
              </p>
            {/if}

            {#if got === null}
              {#if rowsQ.state.error}
                <p class="note warn">종목 행을 받지 못함 — {describeError(rowsQ.state.error)} · <button type="button" class="more inline" onclick={() => paged && rowsQ.reload({ kind: 'screenerRows', market, snapshot: paged.snapshot })}>다시 받기</button></p>
              {:else}
                <SkLines lines={8} />
              {/if}
            {:else if rows.length}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead>
                    <tr><th>종목</th><th>등급</th><th>그룹</th><th>근거(값 · 원천 · 기준일)</th><th class="num">회사순위</th></tr>
                  </thead>
                  <tbody>
                    {#each rows.slice(0, limit) as r (r.code)}
                      {@const ev = evidenceLines(r)}
                      <tr>
                        <td class="who">
                          <button type="button" class="link" onclick={(e) => openSymbol(e, market, r)}>{r.name ?? r.code}</button>
                          <span class="dim mono"> {r.code}</span>
                          {#if r.sector}<span class="sub">{r.sector}</span>{/if}
                        </td>
                        <td class="grade" data-l="등급">
                          {#if r.grade}<b>{r.grade}</b>{:else}<span class="dim" use:tip={r.reasons.grade ?? null}>미정</span>{/if}
                        </td>
                        <td class="groups" data-l="그룹">
                          {#each r.groups as g (g)}<span class="chip">{GROUP_LABEL[g] ?? g}</span>{/each}
                          {#if r.catalyst_kinds.length}<span class="sub">{r.catalyst_kinds.map((k) => CATALYST_LABEL[k] ?? k).join(' · ')}</span>{/if}
                          {#if r.factor?.flags.length}<span class="sub warn">{r.factor.flags.map(flagText).join(' · ')}</span>{/if}
                        </td>
                        <td class="ev" data-l="근거">
                          {#if r.conditions}
                            <span class="cond">
                              {#each conditionSummary(r) as g, i (g.word)}{i > 0 ? ' · ' : ''}<span class:dim={g.word !== '충족'}>{g.word} {g.labels.join(' · ')}</span>{/each}
                            </span>
                          {:else if r.reasons.conditions}
                            <span class="sub">{r.reasons.conditions}</span>
                          {/if}
                          {#if ev.length}
                            <ul>
                              {#each ev.slice(0, open[r.code] ? ev.length : 3) as e, i (i)}
                                <li><span class="pt">{e.part}</span> {evidenceValue(e.value, e.part, market)}<span class="src" use:tip={e.source}>{' · '}{sourceWord(e.source)}{e.as_of ? ` · ${dateWord(e.as_of)}` : ''}</span></li>
                              {/each}
                            </ul>
                          {/if}
                        </td>
                        <td class="num fac" data-l="회사순위">
                          {#if r.factor}
                            <span>{factorLine(r.factor, market).join(' · ')}</span>
                            {#if open[r.code] && r.factor.axis_values}
                              <span class="sub">
                                {#each axisPairs(r.factor) as a, i (a.axis)}{i > 0 ? ' · ' : ''}<span use:tip={`원값 ${num(a.value)}`}><Term domain="factorFamily" code={a.axis} /> {topShare(a.pct) ?? num(a.value)}</span>{/each}
                              </span>
                            {/if}
                            {#if open[r.code] && r.factor.fiscal_period_end}<span class="sub">재무 {dateWord(r.factor.fiscal_period_end)} 기말 · 종가 {dateWord(r.factor.trading_date)}</span>{/if}
                          {:else}
                            <span class="dim">{r.reasons.factor ?? '—'}</span>
                          {/if}
                          {#if ev.length > 3 || r.factor?.axis_values || r.factor?.fiscal_period_end}
                            <button type="button" class="more inline" onclick={() => (open[r.code] = !open[r.code])}>{open[r.code] ? '접기' : '전체 보기'}</button>
                          {/if}
                        </td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
              {#if rows.length > limit}
                <button type="button" class="more" onclick={() => (limit += STEP)}>더 보기 · {rows.length - limit}종목 남음</button>
              {/if}
            {:else}
              <p class="note">이 그룹에 선 종목 없음</p>
            {/if}
            {#if d.refused_files.length}
              <p class="note warn" use:tip={d.refused_files.map((f) => `${f.file}: ${f.reason}`).join('\n')}>못 읽은 스냅샷 {d.refused_files.length}개</p>
            {/if}
          {:else}
            <p class="blank">{marketWord(market)} 종목 발굴 — {reasonText(m.discover_blank_reason)}</p>
          {/if}
        </Section>

        <!-- 태그 적중률 한 줄 -->
        <Section id="{market}-tags" title="태그 적중률">
          {#if m.tag_edge}
            {@const t = m.tag_edge}
            <p class="line" use:tip={`검정 대상 ${countText(t.n_tags_in_fdr_family)}개 · ${t.fdr_method ?? '—'} q ≤ ${t.fdr_level ?? '—'} — 생산자의 스크리닝 표지이지 증명된 우위가 아니다.`}>
              {dateWord(t.report_date)} 기준 · 태그 {countText(t.n_tags)}개 중 통계적으로 유의 {countText(t.n_significant)}개
            </p>
            {#if t.significant.length}
              <ul class="tags">
                {#each t.significant as s, i (s.tag ?? i)}
                  <li>
                    <Term domain="tag" code={s.tag} />
                    <span class="dim tnum" use:tip={`q ${s.q_value === null ? '—' : nf3.format(s.q_value)}`}>표본 {countText(s.treat_n)} · 적중 {share(s.pooled_treat_rate)} (태그 없는 쪽 {share(s.pooled_control_rate)})</span>
                  </li>
                {/each}
              </ul>
            {/if}
          {:else}
            <p class="blank">{marketWord(market)} 태그 적중률 — {reasonText(m.tag_edge_blank_reason)}</p>
          {/if}
        </Section>
      </div>
    {/snippet}
  </TopicBody>
</div>

<style>
  .screener {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-16);
  }

  .grid {
    display: grid;
    row-gap: var(--sp-24);
    min-width: 0;
  }

  .note,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .warn {
    color: var(--ink);
  }

  .line {
    font-size: var(--fs-14);
    color: var(--ink2);
    margin-bottom: 6px;
    overflow-wrap: anywhere;
  }

  .tags {
    display: grid;
    gap: 4px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-14);
  }

  .more {
    justify-self: start;
    margin-top: 8px;
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .more.inline {
    margin-top: 4px;
    padding: 0 8px;
    font-size: var(--fs-12);
  }

  .more:hover {
    background: var(--s2);
  }

  .tbl-wrap {
    overflow-x: auto;
    margin-top: 8px;
  }

  .tbl {
    width: 100%;
    min-width: 960px;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 8px 8px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .who {
    min-width: 10em;
  }

  .grade {
    width: 4em;
  }

  .groups {
    width: 12em;
  }

  .ev {
    width: 46%;
  }

  .ev ul {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .pt {
    color: var(--ink2);
  }

  .cond {
    display: block;
    margin-bottom: 2px;
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .src,
  .sub {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sub {
    display: block;
    margin-top: 2px;
  }

  .sub.warn {
    color: var(--ink2);
  }

  .chip {
    display: inline-block;
    margin: 0 4px 4px 0;
    padding: 0 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink);
    white-space: nowrap;
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink);
    background: none;
    border: 0;
    cursor: pointer;
    text-align: left;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  /* 폰(≤ 760px): 가로로 밀지 않고 종목마다 [이름 · 등급] / 그룹 / 근거 / 회사순위로 쌓는다(칸 이름은 칸 위에). */
  @media (max-width: 760px) {
    .screener {
      gap: 8px;
    }

    .line {
      font-size: var(--fs-13);
      line-height: 1.4;
      margin-bottom: 4px;
    }

    .note,
    .blank {
      font-size: var(--fs-12);
      line-height: 1.4;
    }

    .tbl-wrap {
      overflow-x: visible;
      margin-top: 4px;
    }

    .tbl {
      min-width: 0;
      font-size: var(--fs-13);
    }

    .tbl thead {
      display: none;
    }

    .tbl tbody {
      display: block;
    }

    .tbl tr {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      gap: 4px 12px;
      padding: 8px 0;
      border-top: 1px solid var(--line);
    }

    .tbl td {
      display: block;
      width: auto;
      padding: 0;
      border-top: 0;
      min-width: 0;
    }

    .tbl td.groups,
    .tbl td.ev,
    .tbl td.fac {
      grid-column: 1 / -1;
      text-align: left;
    }

    .tbl td.ev::before,
    .tbl td.fac::before {
      content: attr(data-l);
      display: block;
      font-size: var(--fs-12);
      color: var(--ink3);
    }
  }
</style>
