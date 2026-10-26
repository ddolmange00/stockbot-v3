<script lang="ts">
  /**
   * 종목 · 꿀종목(정민님 2026-10-26 — "꿀종목 = 회사순위와 같은 개념, 하나로 · 굳이 일 두 번 하지 말고"): 탄탄하고 이익이 늘고 현금흐름이
   * 좋고 저평가거나 공시가 좋은 회사(회사 등급 S)를, 오늘 후보든 아니든 날마다 넘겨 가며 좋은 셋업이 생길 때까지 본다.
   * 원천 = `ui.screener.v1` `markets.<M>.discover`(honey.2026-10-26.1): 서버가 그 시장 최신 `scrin_honey` 판정 회차를 읽고 러너 사실
   * (후보 카드 · 보유 · C·D 이름)을 겹친다. 행은 `/api/v1/screener/rows` 쪽으로 받는다(옛 서버면 주제 안 행).
   * 화면은 점수 · 등급 · 상태 · 꼬리표 · 편입 날 수를 만들지 않는다 — 서버 값을 옮기고, 거르기는 서버 행을 빼기만 한다(서버 순서 그대로).
   * 폰(≤ 760px): 종목마다 요약 한 줄(이름 · 등급/점수 · 상태 · 꼬리표) + [자세히] = 근거 칸 · 가격 위치 · 편입 전부(높이로 자르지 않는다).
   */
  import type { DiscoverMarket, DiscoverRow, DiscoverTable, HoneyStatus, HoneyTag } from '../../data/discover';
  import { HONEY_STATUSES, HONEY_TAGS } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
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
  import { STATUS_LABEL, TAG_LABEL, dateWord, itemCell, itemColumns, itemLabel, priceFacts, rowTags, rowsOf, shareText, sinceCell, statusCell, tagTip, unitText } from './discoverTable';

  $effect(() => demandTopics('discover-screener', ['screener']));

  const topic = $derived(desk.screener);
  const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });
  const nf3 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 3 });

  function share(value: unknown): string {
    return typeof value === 'number' && Number.isFinite(value) ? `${nf2.format(value * 100)}%` : '—';
  }

  /** 기준 줄의 툴팁 — 판정 규칙 · 생산 시각 · 판정 수(화면 줄에는 세션과 등급 수만). */
  function asofTip(d: DiscoverTable): string {
    return [
      `판정 규칙 ${d.rule ?? reasonText(d.reasons.rule)}`,
      `판정 세션 ${d.session ?? reasonText(d.reasons.session)}`,
      `생산 ${d.produced_at ? kstStamp(d.produced_at, now.minute) : reasonText(d.reasons.produced_at)}`,
      `점수 낸 종목 ${countText(d.counts.scored)} / 판정 대상 ${countText(d.counts.names)}`,
    ].join('\n');
  }

  function marketWord(m: DiscoverMarket): string {
    return m === 'KR' ? '국장' : '미장';
  }

  type StatusId = HoneyStatus | 'all';
  type TagId = HoneyTag | 'all';
  const STATUS_CHIPS: readonly StatusId[] = ['all', ...HONEY_STATUSES];
  const TAG_CHIPS: readonly TagId[] = ['all', ...HONEY_TAGS];

  // 행이 가벼워 50행씩(2,000행 한 번에 그리기 방지 — 10-11 감사 그대로).
  const STEP = 50;
  let status = $state<StatusId>('all');
  let tag = $state<TagId>('all');
  let limit = $state(STEP);
  let open = $state<Record<string, boolean>>({});
  let shownFor = '';
  $effect.pre(() => {
    const key = `${st.screenerMarket}|${status}|${tag}`;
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

  /** 계약에 맞지 않아 뺀 이 시장 행의 코드(주제 안 행 · 쪽으로 받은 행) — 사유 원문은 개발자 콘솔에. */
  function droppedCodes(market: DiscoverMarket): string[] {
    const inTopic = (topic.env?.data.row_defects ?? []).filter((x) => x.list.includes(`.markets.${market}.`));
    const pagedEnv = paged ? rowsQ.state.env : null;
    const inPages = pagedEnv && pagedEnv.data.market === market ? pagedEnv.data.row_defects : [];
    return [...inTopic, ...inPages].map((x) => x.id ?? `#${x.index + 1}`);
  }

  function openSymbol(e: MouseEvent, market: DiscoverMarket, r: DiscoverRow) {
    overlays.open('drawer', { type: 'symbol', market, code: r.code }, { returnFocus: e.currentTarget as HTMLElement });
  }

  function statusCount(d: DiscoverTable, s: StatusId): number | null {
    return s === 'all' ? d.counts.listed : d.counts.status[s];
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
  </div>
  <TopicBody state={topic} topic="screener">
    {#snippet skeleton()}<SkLines lines={10} />{/snippet}
    {#snippet children(env)}
      {@const market = st.screenerMarket}
      {@const m = env.data.markets[market]}
      <div class="grid">
        <Section id="{market}-discover" title="{marketWord(market)} 꿀종목" meta={m.discover ? { tone: 'muted', text: `${countText(m.discover.counts.listed)}종목` } : null}>
          {#if m.discover}
            {@const d = m.discover}
            {@const got = allRows(d.rows)}
            {@const rows = rowsOf(got ?? [], status, tag)}
            {@const cols = itemColumns(got ?? [])}
            {@const dropped = droppedCodes(market)}
            <!-- 요약 맨 위: 판정 세션 · 등급 수(서버 수). 규칙 · 생산 시각 · 판정 수는 툴팁(2026-10-26 정민님 폰 점검 — 개발 글은 툴팁으로). -->
            <p class="line" use:tip={asofTip(d)}>
              {#if d.session}{dateWord(d.session)} 세션 판정{:else}판정 세션 — {reasonText(d.reasons.session)}{/if}
              <span class="dim"> · 등급 {#each d.counts.grades as [k, n], i (k)}{i > 0 ? ' · ' : ''}{k} {countText(n)}{/each}</span>
            </p>

            <div class="chips" role="group" aria-label="상태">
              {#each STATUS_CHIPS as s (s)}
                <button type="button" class="chip" aria-pressed={status === s} onclick={() => (status = s)}>
                  {s === 'all' ? '전체' : STATUS_LABEL[s]} <span class="tnum">{countText(statusCount(d, s))}</span>
                </button>
              {/each}
            </div>
            <div class="chips" role="group" aria-label="꼬리표">
              {#each TAG_CHIPS as t (t)}
                <button type="button" class="chip" aria-pressed={tag === t} onclick={() => (tag = t)}>
                  {#if t === 'all'}꼬리표 전체{:else}{TAG_LABEL[t]} <span class="tnum">{countText(d.counts.tags[t])}</span>{/if}
                </button>
              {/each}
            </div>

            {#if d.gaps.length || d.rows_truncated || dropped.length}
              <p class="note">
                {#if d.rows_truncated}<span use:tip={'서버 응답 크기 상한 — 앞 종목만 실림'}>{countText(d.rows_total_count)}종목 중 {d.rows.length}종목만 받음</span>{/if}
                {#if d.gaps.length}{d.rows_truncated ? ' · ' : ''}<span use:tip={d.gaps.slice(0, 20).map((g) => `${g.field} — ${g.reason}`).join('\n')}>값이 없는 칸 {d.gaps.length}</span>{/if}
                {#if dropped.length}{d.rows_truncated || d.gaps.length ? ' · ' : ''}<span use:tip={dropped.join(' · ')}>형식이 맞지 않아 뺀 종목 {dropped.length}</span>{/if}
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
                    <tr>
                      <th>종목</th>
                      <th use:tip={'회사 등급 · 점수(0–1) · 범위 = 아는 항목 가중 ÷ 전체 가중'}>회사 점수</th>
                      {#each cols as id (id)}<th class="num" use:tip={say('storyItem', id, itemLabel(id))}>{itemLabel(id)}</th>{/each}
                      <th>꼬리표</th>
                      <th>상태</th>
                      <th>편입</th>
                      <th class="more-col"><span class="sr">자세히</span></th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each rows.slice(0, limit) as r (r.code)}
                      {@const sc = statusCell(r)}
                      {@const since = sinceCell(r)}
                      {@const price = priceFacts(r)}
                      {@const tags = rowTags(r)}
                      <tr class:open={!!open[r.code]}>
                        <td class="who">
                          <button type="button" class="link" onclick={(e) => openSymbol(e, market, r)} use:tip={r.sector === null && r.reasons.sector ? `업종 — ${r.reasons.sector}` : null}>{r.name ?? r.code}</button>
                          <span class="dim mono"> {r.code}</span>
                          {#if r.sector}<span class="sub">{r.sector}</span>{/if}
                        </td>
                        <td class="grade" data-l="회사 점수">
                          {#if r.grade}<b>{r.grade}</b>{:else}<span class="dim" use:tip={reasonText(r.reasons.grade)}>등급 —</span>{/if}
                          <span class="tnum" use:tip={r.score === null ? reasonText(r.reasons.score) : null}>{unitText(r.score)}</span>
                          <span class="sub" use:tip={'아는 항목 가중 ÷ 전체 가중'}>범위 {shareText(r.coverage)}</span>
                        </td>
                        {#each cols as id (id)}
                          {@const c = itemCell(r, id)}
                          <td class="num it" class:dim={!c.known} data-l={itemLabel(id)} use:tip={c.tip}>
                            {#if c.known}<span class="tnum">{c.text}</span>{:else}<span class="cause">{c.text}</span>{/if}
                          </td>
                        {/each}
                        <td class="tags" data-l="꼬리표">
                          {#each tags as t, i (t)}{i > 0 ? ' · ' : ''}<span class="tag" use:tip={tagTip(r, t)}>{TAG_LABEL[t]}</span>{/each}
                          <span class="sub detail" use:tip={price.tip}><span class="nw">{price.ext200}</span> · <span class="nw">{price.offHigh}</span></span>
                        </td>
                        <td class="state" data-l="상태" use:tip={sc.tip ?? (r.status === 'CANDIDATE' && r.card_grade === null ? reasonText(r.reasons.card_grade) : null)}>
                          <span class:dim={r.status === 'WAITING'}>{sc.text}</span>
                          {#if sc.sub}<span class="sub">{sc.sub}</span>{/if}
                        </td>
                        <td class="since" data-l="편입" use:tip={r.days === null ? reasonText(r.reasons.days) : null}>
                          <span class="tnum">{since.text}</span>
                          {#if since.sub}<span class="sub">{since.sub}</span>{/if}
                        </td>
                        <td class="more-col">
                          <button type="button" class="more inline" aria-expanded={!!open[r.code]} onclick={() => (open[r.code] = !open[r.code])}>{open[r.code] ? '접기' : '자세히'}</button>
                        </td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
              {#if rows.length > limit}
                <button type="button" class="more" onclick={() => (limit += STEP)}>더 보기 · {rows.length - limit}종목 남음</button>
              {/if}
            {:else if (got ?? []).length}
              <p class="note">이 거름에 맞는 종목 없음</p>
            {:else}
              <p class="note">{d.session ? `${dateWord(d.session)} 세션 판정에` : '이 판정에'} 회사 등급 S 종목 없음</p>
            {/if}
          {:else}
            <p class="blank">{marketWord(market)} 꿀종목 — {reasonText(m.discover_blank_reason)}</p>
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
              <ul class="tags-edge">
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

  /* 거름 칩 — 셋업 탭과 같은 결(박스 없이 글자 + 고른 칸 밑줄). */
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 16px;
    margin-bottom: 4px;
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

  .chip:hover {
    color: var(--ink2);
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-bottom-color: var(--ink);
  }

  .chip:focus-visible {
    outline: 2px solid var(--accent);
  }

  .tags-edge {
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
    margin-top: 0;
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
    min-width: 1080px;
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
    width: 6em;
    white-space: nowrap;
  }

  .it {
    width: 6em;
  }

  /* 원인 문장은 낱말 단위로 접는다(좁은 칸에서 낱말 가운데 줄바꿈 없이). */
  .cause {
    font-size: var(--fs-12);
    word-break: keep-all;
    overflow-wrap: normal;
  }

  .tags {
    width: 11em;
  }

  .nw {
    white-space: nowrap;
  }

  .state {
    width: 14em;
  }

  .since {
    width: 6.5em;
    white-space: nowrap;
  }

  /* 데스크 폭: 전 칸이 늘 보이므로 [자세히] 칸은 없다. */
  .more-col {
    display: none;
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .sub {
    display: block;
    margin-top: 2px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .tag {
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

  /*
   * 폰(≤ 760px — 데스크의 폰 경계): 종목마다 요약 한 줄 [이름 · 등급/점수] / [상태 · 꼬리표 · 자세히]. [자세히] = 근거 칸 · 가격 위치 · 편입을
   * 칸 이름과 함께 한 줄씩 펼친다(display 로만 — 높이로 자르지 않는다).
   */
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

    .chips {
      gap: 0 14px;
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

    /* 요약 순서 = 이름 · 등급/점수 / 상태 · [자세히] / 꼬리표, 펼치면 근거 칸 · 편입(칸 순서 그대로). */
    .tbl td.who {
      order: 1;
    }

    .tbl td.grade {
      order: 2;
      text-align: right;
    }

    .tbl td.state {
      order: 3;
    }

    .tbl td.more-col {
      order: 4;
    }

    .tbl td.tags {
      order: 5;
    }

    .tbl td.it {
      order: 6;
    }

    .tbl td.since {
      order: 7;
    }

    .tbl td.grade .sub {
      display: none;
    }

    .tbl td.state {
      grid-column: 1;
    }

    .tbl td.more-col {
      display: block;
      grid-column: 2;
      text-align: right;
    }

    .tbl td.tags {
      grid-column: 1 / -1;
    }

    .tbl td.tags:not(:has(.tag)) {
      display: none;
    }

    /* 요약 줄에는 근거 칸 · 가격 위치 · 편입을 싣지 않는다 — [자세히]로 펼친다. */
    .tbl td.it,
    .tbl td.since,
    .tbl td .detail {
      display: none;
    }

    .tbl tr.open td.tags {
      display: block;
    }

    .tbl tr.open td.grade .sub,
    .tbl tr.open td .detail {
      display: block;
    }

    /* 근거 칸 = 칸 이름 왼쪽 · 값 오른쪽 한 줄씩(모르는 값은 원인 문장 전체 — 툴팁에만 두지 않는다). */
    .tbl tr.open td.it {
      display: flex;
      grid-column: 1 / -1;
      justify-content: space-between;
      gap: 12px;
      text-align: right;
    }

    .tbl tr.open td.it::before {
      content: attr(data-l);
      flex: none;
      color: var(--ink3);
      font-size: var(--fs-12);
      text-align: left;
    }

    /* 편입 = "편입 4일째 · 10.20부터" 한 줄(칸 이름은 글 안에 있다). */
    .tbl tr.open td.since {
      display: block;
      grid-column: 1 / -1;
      color: var(--ink2);
    }

    .tbl tr.open td.since .sub {
      display: inline;
      margin: 0 0 0 6px;
    }
  }
</style>
