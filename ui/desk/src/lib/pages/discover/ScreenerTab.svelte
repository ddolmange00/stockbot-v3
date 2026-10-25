<script lang="ts">
  /**
   * 종목 · 종목 발굴(FIX-1021 B5 — 옛 꿀종목 4조건 표 + 회사순위 판을 한 표로, 정민님 10-21 "하나로 묶어").
   * 원천 = `ui.screener.v1` `markets.<M>.discover`: 서버가 꿀종목 스냅샷의 커널 판정(①~④, ④ = 러너와 같은 완료 일봉 판정)과
   * core 팩터 스크린 전 행을 합쳐, 그룹(꿀종목 · 실적·재무 우량 · 촉매 발생 · 팩터 상위)에 하나라도 선 종목만 근거와 함께 보낸다.
   * 화면은 판정·등급·그룹·판정 불가 요약을 만들지 않는다 — 서버 값을 옮기고, 그룹 거르기는 서버 행을 빼기만 한다.
   * 근거 칸 = 값 · 원천 · 기준일(꿀종목 스냅샷 기준일과 회사순위 거래일을 둘 다 맨 위에). 태그 edge 는 한 줄(검증 본문 = 복기·검증).
   */
  import type { DiscoverMarket, DiscoverRow } from '../../data/discover';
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
  import { countText } from './view';
  import { CATALYST_LABEL, GROUP_LABEL, evidenceLines, factorLine, flagText, rowsOf, verdictWord, axisPairs, CONDITION_LABEL, evidenceValue, sourceWord } from './discoverTable';
  import { GEM_CONDITIONS } from '../../data/discover';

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
            {@const rows = rowsOf(d.rows, group)}
            <!-- 요약 맨 위: 그룹별 수 · 등급 · 기준일 둘 · 판정 불가 한 줄(서버 문장) -->
            <p class="line">
              {#each d.counts.groups as [k, n], i (k)}{i > 0 ? ' · ' : ''}{GROUP_LABEL[k] ?? k} {countText(n)}{/each}
              <span class="dim"> · 등급 {#each d.counts.grades as [k, n], i (k)}{i > 0 ? ' · ' : ''}{k} {countText(n)}{/each}</span>
            </p>
            <p class="line dim">
              {#if d.hidden_gem}
                꿀종목 스냅샷 {d.hidden_gem.as_of_date ?? '—'} 마감 · 판정일 {d.hidden_gem.decision_date ?? '—'}{#if d.hidden_gem.produced_at} (생산 {kstStamp(d.hidden_gem.produced_at, now.minute)}){/if}
              {:else}
                꿀종목 — {reasonText(d.hidden_gem_blank_reason)}
              {/if}
              ·
              {#if d.core_screen}
                회사순위 거래일 {d.core_screen.trading_date ?? '—'} · 순위 {countText(d.core_screen.ranked_count)}/{countText(d.core_screen.universe_count)}
              {:else}
                회사순위 — {reasonText(d.core_screen_blank_reason)}
              {/if}
              ·
              {#if d.chart_batch.judged_on}
                차트 {d.chart_batch.judged_on} 완료 일봉 {countText(d.chart_batch.instruments)}종목
              {:else}
                차트 — {d.chart_batch.reason ?? d.chart_batch.status}
              {/if}
            </p>
            <p class="line">{d.undecided.line}</p>
            {#if d.chart_batch.status === 'REFUSED' || d.chart_batch.failures.length}
              <p class="note warn">차트 판정 — {d.chart_batch.reason ?? ''}{d.chart_batch.failures.join(' · ')}</p>
            {/if}
            <!-- 원천 상태 · 응답 상한은 한 줄 숫자로, 원천 id · 상태 코드 원문은 툴팁(정민님 10-25 E13 "코드 글자 제거"). -->
            {#if d.unsupported.length || d.sources.some((x) => x.status !== 'OK') || d.rows_truncated}
              {@const bad = d.sources.filter((x) => x.status !== 'OK')}
              <p class="note">
                {#if d.rows_truncated}<span use:tip={'서버 응답 크기 상한 — 그룹 많은 순 앞 종목만 실림'}>{countText(d.rows_total_count)}종목 중 앞 {d.rows.length}종목</span>{/if}
                {#if bad.length}{d.rows_truncated ? ' · ' : ''}<span use:tip={bad.map((x) => `${x.source_id} ${x.status ?? '—'}${x.detail ? ` (${x.detail})` : ''}`).join(' · ')}>일부 원천 덜 들어옴 {bad.length}곳</span>{/if}
                {#if d.unsupported.length}{d.rows_truncated || bad.length ? ' · ' : ''}<span use:tip={d.unsupported.map(([k, why]) => `${k}: ${why}`).join(' · ')}>원천 없는 입력 {d.unsupported.length}개</span>{/if}
              </p>
            {/if}

            {#if rows.length}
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
                          {#if ev.length}
                            <ul>
                              {#each ev.slice(0, open[r.code] ? ev.length : 3) as e, i (i)}
                                <li><span class="pt">{e.part}</span> {evidenceValue(e.value, e.part, market)}<span class="src" use:tip={e.source}> · {sourceWord(e.source)}{e.as_of ? ` · ${e.as_of}` : ''}</span></li>
                              {/each}
                            </ul>
                            {#if ev.length > 3}
                              <button type="button" class="more inline" onclick={() => (open[r.code] = !open[r.code])}>{open[r.code] ? '접기' : `근거 ${ev.length - 3}개 더`}</button>
                            {/if}
                          {/if}
                          {#if r.conditions}
                            <span class="sub">
                              {#each GEM_CONDITIONS as c, i (c)}{i > 0 ? ' · ' : ''}<span use:tip={r.conditions[c].parts.map((p) => `${p.part}: ${p.value}`).join('\n') || null}>{CONDITION_LABEL[c]} {verdictWord(r.conditions[c].verdict)}</span>{/each}
                            </span>
                          {:else}
                            <span class="sub">{r.reasons.conditions ?? ''}</span>
                          {/if}
                        </td>
                        <td class="num fac" data-l="회사순위">
                          {#if r.factor}
                            <span>{factorLine(r.factor, market).join(' · ')}</span>
                            {#if r.factor.axis_values}
                              <span class="sub">
                                {#each axisPairs(r.factor) as a, i (a.axis)}{i > 0 ? ' · ' : ''}<Term domain="factorFamily" code={a.axis} /> {num(a.value)}({share(typeof a.pct === 'number' ? a.pct / 100 : null)}){/each}
                              </span>
                            {/if}
                            {#if r.factor.fiscal_period_end}<span class="sub">회계 {r.factor.fiscal_period_end} · 거래일 {r.factor.trading_date ?? '—'}</span>{/if}
                          {:else}
                            <span class="dim">{r.reasons.factor ?? '—'}</span>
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
              <p class="note warn">읽지 않은 스냅샷 파일 {#each d.refused_files as f, i (f.file)}{i > 0 ? ' · ' : ''}{f.file}: {f.reason}{/each}</p>
            {/if}
          {:else}
            <p class="blank">{marketWord(market)} 종목 발굴 — {reasonText(m.discover_blank_reason)}</p>
          {/if}
        </Section>

        <!-- 태그 edge 한 줄 -->
        <Section id="{market}-tags" title="태그 적중 한 줄">
          {#if m.tag_edge}
            {@const t = m.tag_edge}
            <p class="line">
              {t.report_date ?? '—'} 리포트 · 태그 {countText(t.n_tags)}개(FDR 대상 {countText(t.n_tags_in_fdr_family)}) 중 유의 {countText(t.n_significant)}개
              <span class="dim" use:tip={'생산자의 스크리닝 플래그 — 증명된 edge 가 아니다.'}>· {t.fdr_method ?? '—'} q ≤ {t.fdr_level ?? '—'}</span>
            </p>
            {#if t.significant.length}
              <ul class="tags">
                {#each t.significant as s, i (s.tag ?? i)}
                  <li>
                    <Term domain="tag" code={s.tag} />
                    <span class="dim tnum">처치 {countText(s.treat_n)} · 적중 {share(s.pooled_treat_rate)} vs 대조 {share(s.pooled_control_rate)} · q {s.q_value === null ? '—' : nf3.format(s.q_value)}</span>
                  </li>
                {/each}
              </ul>
            {/if}
          {:else}
            <p class="blank">{marketWord(market)} 태그 edge — {reasonText(m.tag_edge_blank_reason)}</p>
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
