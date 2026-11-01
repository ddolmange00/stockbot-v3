<script lang="ts">
  /**
   * 종목 · 꿀종목(정민님 2026-10-26 — "꿀종목 = 회사순위와 같은 개념, 하나로 · 굳이 일 두 번 하지 말고"): 탄탄하고 이익이 늘고 현금흐름이
   * 좋고 저평가거나 공시가 좋은 회사(회사 등급 S)를, 오늘 후보든 아니든 날마다 넘겨 가며 좋은 셋업이 생길 때까지 본다.
   * 원천 = `ui.screener.v1` `markets.<M>.discover`(honey.2026-10-26.1): 서버가 그 시장 최신 `scrin_honey` 판정 회차를 읽고 러너 사실
   * (후보 카드 · 보유 · C·D 이름)을 겹친다. 행은 `/api/v1/screener/rows` 쪽으로 받는다(옛 서버면 주제 안 행).
   * 화면은 점수 · 등급 · 상태 · 꼬리표 · 편입 날 수를 만들지 않는다 — 서버 값을 옮기고, 거르기는 서버 행을 빼기만 한다(서버 순서 그대로).
   * 폰(≤ 760px, 정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다" — 꿀종목 폰 시안 A): 종목마다 한 행(`PhoneRow` — 이름 · 코드 |
   * "S 0.85", 회색 한 줄 = 지금 상태(오늘 후보만 강조색), 작은 줄 = 편입 N일째). 누르면 아래 시트에 데스크 표의 나머지 전부(상태 · 전략 ·
   * 업종 · 근거 범위 · 회사 근거 칸(모르는 값은 원인의 말) · 가격 위치 두 숫자 · 꼬리표 · 편입 시작일)와 [종목 화면 열기].
   * 거름 = 시장 · 상태 칩 한 줄 · 꼬리표 칩 한 줄(누르는 높이 44px).
   * 10-27 폰 문법(정민님 "저런느낌좋아" — 50줄이 구분 없이 이어지던 것): 상태 칩 '전체'면 상태 묶음(오늘 후보 · 보유 · 셋업 있음·등급 미달 ·
   * 셋업 대기) 머리 밑에 앞 5줄 + [더 보기](50줄씩), 상태 칩 하나면 그 묶음만 앞 12줄. 줄 앞 원(이름 첫 글자 · 미장 티커), 회색 줄은 묶음
   * 머리가 말한 상태를 되풀이하지 않는다(`phoneGroupLine`).
   */
  import type { DiscoverMarket, DiscoverRow, DiscoverTable, HoneyStatus, HoneyTag } from '../../data/discover';
  import { HONEY_STATUSES, HONEY_TAGS } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { plainWords } from '../analysis/plainWords';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import { firstShown, groupInOrder, moreLabel, nextShown } from '../../widgets/phoneList';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import Section from '../auto/Section.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { discoverState as st } from './state.svelte';
  import { DetailQuery } from './detail.svelte';
  import type { DetailRequest } from '../../data/scenarioRequest';
  import { describeError } from '../../data/protocol';
  import { countText } from './view';
  import { leadOf } from '../auto/ledgerPhone';
  import {
    HONEY_GROUP_LABEL,
    HONEY_GROUP_ORDER,
    honeyGroupOf,
    phoneGroupLine,
    STATUS_LABEL,
    STATUS_SHORT,
    TAG_LABEL,
    dateWord,
    itemCell,
    columnCause,
    itemColumns,
    itemLabel,
    phoneLine,
    priceFacts,
    rowTags,
    rowsOf,
    scoreWord,
    shareText,
    signedPct,
    sinceCell,
    statusCell,
    tagTip,
    unitText,
  } from './discoverTable';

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

  /** 값이 없는 칸(서버 gaps — 칸 · 사유, 앞 20개). */
  function gapsTip(d: DiscoverTable): string {
    return d.gaps.slice(0, 20).map((g) => `${g.field} — ${g.reason}`).join('\n');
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
  /** 폰 묶음마다 앞 몇 줄 — 묶음이 둘 이상이면 5(묶음 머리가 한 화면에 함께 보이게), 상태 칩 하나면 12. */
  const FIRST_GROUPED = 5;
  const FIRST_ALONE = 12;
  let status = $state<StatusId>('all');
  let tag = $state<TagId>('all');
  let limit = $state(STEP);
  /** 폰 — 묶음마다 펼친 줄 수(없으면 앞 몇 줄). */
  let shownBy = $state<Record<string, number>>({});
  let shownFor = '';
  $effect.pre(() => {
    const key = `${st.screenerMarket}|${status}|${tag}`;
    if (key !== shownFor) {
      shownFor = key;
      limit = STEP;
      shownBy = {};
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

  const phone = $derived(viewport.narrow);
  /** 폰 시트에 연 종목(행 · 그 행의 항목 칸 · 시장 — 행은 받은 그대로). 닫히는 동안에도 내용이 남게 열림과 따로 둔다. */
  let sheet = $state.raw<{ market: DiscoverMarket; row: DiscoverRow; cols: string[] } | null>(null);
  let sheetOpen = $state(false);

  function openSheet(market: DiscoverMarket, row: DiscoverRow, cols: string[]) {
    sheet = { market, row, cols };
    sheetOpen = true;
  }

  /** 등급별 수 한 줄(서버 수 · 서버 순서). `SHORT` = 근거 부족(honey.2026-10-27.2 — 이익 성장 · 현금 품질 중 모름이라 등급을 매기지 않은 회사). */
  function gradeText(d: DiscoverTable): string {
    return `등급 ${d.counts.grades.map(([k, n]) => `${k === 'SHORT' ? '근거 부족' : k} ${countText(n)}`).join(' · ')}`;
  }

  /** 시트의 회사 근거 칸 — 아는 값은 두 자리, 모르는 값은 원인의 말을 값 자리에(툴팁 = 항목 설명). */
  function itemFacts(r: DiscoverRow, cols: readonly string[]): Fact[] {
    return cols.map((id) => {
      const c = itemCell(r, id);
      return { label: itemLabel(id), value: c.known ? c.text : null, why: c.known ? null : c.text, hint: c.tip };
    });
  }

  function openAnalysis(market: DiscoverMarket, code: string) {
    sheetOpen = false;
    router.navigate(analysisPath(market, code));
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
            {#if phone}
              <!-- 폰: 판정 세션 한 줄 — 등급 수 · 규칙 · 생산 시각 · 값이 없는 칸은 누르면 뜨는 툴팁(숫자는 머리의 종목 수 하나). -->
              <p class="line" use:tip={[asofTip(d), gradeText(d), d.gaps.length ? `값이 없는 칸 ${d.gaps.length}\n${gapsTip(d)}` : ''].filter(Boolean).join('\n')}>
                {#if d.session}{dateWord(d.session)} 세션 판정{:else}판정 세션 — {reasonText(d.reasons.session)}{/if}
              </p>
              <div class="pchips" role="group" aria-label="상태">
                {#each STATUS_CHIPS as s (s)}
                  <button type="button" class="pchip press" aria-pressed={status === s} onclick={() => (status = s)}>
                    <span>{s === 'all' ? '전체' : STATUS_SHORT[s]} <span class="tnum">{countText(statusCount(d, s))}</span></span>
                  </button>
                {/each}
              </div>
              <div class="tchips" role="group" aria-label="꼬리표">
                {#each TAG_CHIPS as t (t)}
                  <button type="button" class="tchip" aria-pressed={tag === t} onclick={() => (tag = t)}>
                    {#if t === 'all'}꼬리표 전체{:else}{TAG_LABEL[t]} <span class="tnum">{countText(d.counts.tags[t])}</span>{/if}
                  </button>
                {/each}
              </div>
            {:else}
              <p class="line" use:tip={asofTip(d)}>
                {#if d.session}{dateWord(d.session)} 세션 판정{:else}판정 세션 — {reasonText(d.reasons.session)}{/if}
                <span class="dim"> · {gradeText(d)}</span>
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
            {/if}

            <!-- 폰은 값이 없는 칸 수를 판정 세션 줄의 툴팁으로(10-27 폰 문법 — 목록 위 사유 줄을 줄임), 받지 못한 종목 수는 그대로 보인다. -->
            {@const gapsShown = phone ? 0 : d.gaps.length}
            {#if gapsShown || d.rows_truncated || dropped.length}
              <p class="note">
                {#if d.rows_truncated}<span use:tip={'서버 응답 크기 상한 — 앞 종목만 실림'}>{countText(d.rows_total_count)}종목 중 {d.rows.length}종목만 받음</span>{/if}
                {#if gapsShown}{d.rows_truncated ? ' · ' : ''}<span use:tip={gapsTip(d)}>값이 없는 칸 {d.gaps.length}</span>{/if}
                {#if dropped.length}{d.rows_truncated || gapsShown ? ' · ' : ''}<span use:tip={dropped.join(' · ')}>형식이 맞지 않아 뺀 종목 {dropped.length}</span>{/if}
              </p>
            {/if}

            {#if got === null}
              {#if rowsQ.state.error}
                <p class="note warn">종목 행을 받지 못함 — {describeError(rowsQ.state.error)} · <button type="button" class="more inline" onclick={() => paged && rowsQ.reload({ kind: 'screenerRows', market, snapshot: paged.snapshot })}>다시 받기</button></p>
              {:else}
                <SkLines lines={8} />
              {/if}
            {:else if rows.length && phone}
              <!-- 폰(10-27 폰 문법): 상태 묶음 머리(상태 칩 '전체'일 때 — 칩 하나를 고르면 칩이 상태를 말함) + 묶음마다 앞 몇 줄 + [더 보기].
                   줄의 회색 말 = 상태 밖의 것(카드 등급 · 셋업 · 꼬리표 · 업종). -->
              {@const pgs = groupInOrder(rows, honeyGroupOf, HONEY_GROUP_ORDER)}
              {@const first = pgs.length > 1 ? FIRST_GROUPED : FIRST_ALONE}
              {#each pgs as pg (pg.key)}
                {@const n = shownBy[pg.key] ?? firstShown(pg.items.length, first)}
                {@const ml = moreLabel(pg.items.length, n, first)}
                {#if status === 'all'}<PhoneHead level="group" title={HONEY_GROUP_LABEL[pg.key]} aside="{pg.items.length.toLocaleString('ko-KR')}종목" />{/if}
                <div class="plist">
                  {#each pg.items.slice(0, n) as r (r.code)}
                    <PhoneRow
                      title={r.name ?? r.code}
                      aside={r.name ? r.code : null}
                      lead={leadOf(r.name ?? r.code, r.code)}
                      line={phoneGroupLine(r)}
                      value={scoreWord(r)}
                      note={r.days === null ? null : sinceCell(r).text}
                      label="{r.name ?? r.code} 자세히"
                      onopen={() => openSheet(market, r, cols)}
                    />
                  {/each}
                </div>
                {#if ml}<PhoneMore text={ml} onclick={() => (shownBy = { ...shownBy, [pg.key]: nextShown(pg.items.length, n, first, STEP) })} />{/if}
              {/each}
            {:else if rows.length}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead>
                    <tr>
                      <th>종목</th>
                      <th use:tip={'회사 등급 · 점수(0–1) · 범위 = 아는 항목 가중 ÷ 전체 가중'}>회사 점수</th>
                      {#each cols as id (id)}
                        {@const cc = columnCause(rows, id)}
                        <th class="num" use:tip={say('storyItem', id, itemLabel(id))}>{itemLabel(id)}{#if cc}<span class="sub cause">{cc}</span>{/if}</th>
                      {/each}
                      <th>꼬리표</th>
                      <th>상태</th>
                      <th>편입</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each rows.slice(0, limit) as r (r.code)}
                      {@const sc = statusCell(r)}
                      {@const since = sinceCell(r)}
                      {@const price = priceFacts(r)}
                      {@const tags = rowTags(r)}
                      <tr>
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
                            {#if c.known}<span class="tnum">{c.text}</span>{:else if columnCause(rows, id)}—{:else}<span class="cause">{c.text}</span>{/if}
                          </td>
                        {/each}
                        <td class="tags" data-l="꼬리표">
                          {#each tags as t, i (t)}{i > 0 ? ' · ' : ''}<span class="tag" use:tip={tagTip(r, t)}>{TAG_LABEL[t]}</span>{/each}
                          <span class="sub" use:tip={price.tip}><span class="nw">{price.ext200}</span> · <span class="nw">{price.offHigh}</span></span>
                        </td>
                        <td class="state" data-l="상태" use:tip={sc.tip ?? (r.status === 'CANDIDATE' && r.card_grade === null ? reasonText(r.reasons.card_grade) : null)}>
                          <span class:dim={r.status === 'WAITING'}>{sc.text}</span>
                          {#if sc.sub}<span class="sub">{sc.sub}</span>{/if}
                        </td>
                        <td class="since" data-l="편입" use:tip={r.days === null ? reasonText(r.reasons.days) : null}>
                          <span class="tnum">{since.text}</span>
                          {#if since.sub}<span class="sub">{since.sub}</span>{/if}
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
            {@const why = plainWords(reasonText(m.discover_blank_reason))}
            <p class="blank" use:tip={why.raw}>{why.text}</p>
          {/if}
        </Section>

        <!-- 꼬리표 적중률 한 줄(화면 이름 = 꼬리표 — 표의 꼬리표 열과 한 이름, 2026-11-02 화면 점검) -->
        <Section id="{market}-tags" title="꼬리표 적중률">
          {#if m.tag_edge}
            {@const t = m.tag_edge}
            <p class="line" use:tip={`검정 대상 ${countText(t.n_tags_in_fdr_family)}개 · ${t.fdr_method ?? '—'} q ≤ ${t.fdr_level ?? '—'} — 생산자의 스크리닝 표지이지 증명된 우위가 아니다.`}>
              {dateWord(t.report_date)} 기준 · 꼬리표 {countText(t.n_tags)}개 중 통계적으로 유의 {countText(t.n_significant)}개
            </p>
            {#if t.significant.length}
              <ul class="tags-edge">
                {#each t.significant as s, i (s.tag ?? i)}
                  <li>
                    <Term domain="tag" code={s.tag} />
                    <span class="dim tnum" use:tip={`q ${s.q_value === null ? '—' : nf3.format(s.q_value)}`}>표본 {countText(s.treat_n)} · 적중 {share(s.pooled_treat_rate)} (꼬리표 없는 쪽 {share(s.pooled_control_rate)})</span>
                  </li>
                {/each}
              </ul>
            {/if}
          {:else}
            {@const why = plainWords(reasonText(m.tag_edge_blank_reason))}
            <p class="blank" use:tip={why.raw}>{why.text}</p>
          {/if}
        </Section>
      </div>
    {/snippet}
  </TopicBody>
</div>

<!-- 폰 종목 시트(꿀종목 폰 시안 공통 시트): 데스크 표 한 행의 칸 전부 — 상태 · 전략 · 업종 · 점수 · 근거 범위 · 편입 · 회사 근거 칸 ·
     가격 위치 · 꼬리표. 값이 없는 칸은 서버 사유를 그 자리에. -->
{#if sheet}
  {@const r = sheet.row}
  {@const pl = phoneLine(r)}
  {@const sc = statusCell(r)}
  {@const since = sinceCell(r)}
  {@const tags = rowTags(r)}
  {@const price = priceFacts(r)}
  {@const mk = sheet.market}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label="{r.name ?? r.code} 자세히">
    {#snippet head()}
      <div class="sh">
        <!-- 셋업 대기의 꼬리표는 아래 가격 위치 밑에 한 번만. -->
        <span class="sh-line" class:accent={pl.accent}>{r.status === 'WAITING' ? STATUS_LABEL.WAITING : pl.text}</span>
        {#if sc.tip}<span class="sh-sub">{sc.tip}</span>{/if}
      </div>
    {/snippet}
    <div class="sb">
      <div class="sb-top">
        <div class="sb-name">
          <h3>{r.name ?? r.code}</h3>
          <span class="sb-aside">{r.code}{#if r.sector} · {r.sector}{/if}</span>
        </div>
        <b class="sb-score tnum" use:tip={'회사 등급 · 점수(0–1)'}>{scoreWord(r)}</b>
      </div>
      <p class="sb-meta">
        {#if r.days !== null}{since.text}{since.sub ? ` · ${since.sub}` : ''}{:else}편입 — {reasonText(r.reasons.days)}{/if}
        <span use:tip={'아는 항목 가중 ÷ 전체 가중'}> · 근거 범위 {shareText(r.coverage)}</span>
      </p>
      {#if r.grade === null || r.score === null || (r.status === 'CANDIDATE' && r.card_grade === null) || (r.sector === null && r.reasons.sector)}
        <p class="sb-why">
          {#if r.grade === null}<span>등급 — {reasonText(r.reasons.grade)}</span>{/if}
          {#if r.score === null}<span>점수 — {reasonText(r.reasons.score)}</span>{/if}
          {#if r.status === 'CANDIDATE' && r.card_grade === null}<span>후보 카드 등급 — {reasonText(r.reasons.card_grade)}</span>{/if}
          {#if r.sector === null && r.reasons.sector}<span>업종 — {r.reasons.sector}</span>{/if}
        </p>
      {/if}

      <h4 class="sb-h">회사 근거</h4>
      {#if sheet.cols.length}
        <FactList facts={itemFacts(r, sheet.cols)} label="회사 근거" />
      {:else}
        <p class="sb-why">이 판정에 회사 근거 항목이 실리지 않음</p>
      {/if}

      <h4 class="sb-h">가격 위치</h4>
      <div class="sb-pos" use:tip={price.tip}>
        <div>
          <span class="k">200일선 대비</span>
          {#if r.ext200_pct !== null}<b class="tnum">{signedPct(r.ext200_pct)}</b>{:else}<span class="why">{reasonText(r.reasons.ext200_pct)}</span>{/if}
        </div>
        <div>
          <span class="k">1년 고점 대비</span>
          {#if r.off_high_pct !== null}<b class="tnum">{signedPct(r.off_high_pct)}</b>{:else}<span class="why">{reasonText(r.reasons.off_high_pct)}</span>{/if}
        </div>
      </div>
      {#if tags.length}
        <p class="sb-tags">{#each tags as t, i (t)}{i > 0 ? ' · ' : ''}<span use:tip={tagTip(r, t)}>{TAG_LABEL[t]}</span>{/each}</p>
      {/if}

      <button type="button" class="sb-go press" onclick={() => openAnalysis(mk, r.code)}>종목 화면 열기</button>
    </div>
  </Sheet>
{/if}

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

  /* 열 머리의 공통 원인(columnCause) — 열 폭(6em) 안에서 낱말 단위로 접는다. */
  .tbl th .cause {
    max-width: 6em;
    margin-left: auto;
    white-space: normal;
    font-weight: 400;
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
   * 폰(≤ 760px — 꿀종목 폰 시안 A): 표 대신 `PhoneRow` 목록 · 아래 시트. 거름 칩은 누르는 높이 44px(상태 = 면 칩 한 줄, 꼬리표 = 글자 칩 한 줄,
   * 넘치면 그 줄만 옆으로 민다). 글자는 13px 아래로 내리지 않는다.
   */
  .pchips,
  .tchips {
    display: flex;
    gap: 6px;
    overflow-x: auto;
    scrollbar-width: none;
    margin: 0 calc(-1 * var(--gutter, 16px));
    padding: 0 var(--gutter, 16px);
  }

  .pchips::-webkit-scrollbar,
  .tchips::-webkit-scrollbar {
    display: none;
  }

  .pchip {
    flex: none;
    display: inline-flex;
    align-items: center;
    min-height: 44px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    cursor: pointer;
  }

  .pchip > span {
    padding: 8px 11px;
    border-radius: 999px;
    background: var(--s2);
    font-size: 14px;
    color: var(--ink2);
    white-space: nowrap;
    transition:
      background-color var(--dur-hover) var(--ease),
      color var(--dur-hover) var(--ease);
  }

  .pchip[aria-pressed='true'] > span {
    background: var(--ink);
    color: var(--bg);
    font-weight: 600;
  }

  .pchip:focus-visible {
    outline: none;
  }

  .pchip:focus-visible > span {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .tchips {
    gap: 18px;
    margin-bottom: 4px;
  }

  .tchip {
    flex: none;
    min-height: 44px;
    padding: 0;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    font: inherit;
    font-size: 14px;
    color: var(--ink3);
    white-space: nowrap;
    cursor: pointer;
  }

  .tchip[aria-pressed='true'] {
    color: var(--ink);
    font-weight: 600;
    border-bottom-color: var(--ink);
  }

  .tchip:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: -2px;
  }

  .plist {
    display: grid;
    border-top: 1px solid var(--line);
  }

  /* 시트 — 머리(끄는 자리) = 상태 한 줄 + 전략, 몸통 = 이름 · 점수 · 편입 → 회사 근거 → 가격 위치 → 꼬리표 → [종목 화면 열기]. */
  .sh {
    display: grid;
    gap: 2px;
    width: 100%;
    padding: 0 4px 4px;
  }

  .sh-line {
    font-size: 15px;
    font-weight: 600;
    color: var(--ink2);
  }

  .sh-line.accent {
    color: var(--pt-ink);
  }

  .sh-sub {
    font-size: 13px;
    color: var(--ink3);
  }

  .sb {
    display: grid;
    padding: 4px 16px 24px;
    min-width: 0;
  }

  .sb-top {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }

  .sb-name {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .sb-name h3 {
    margin: 0;
    font-size: 22px;
    font-weight: 700;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .sb-aside {
    font-size: 14px;
    color: var(--ink3);
  }

  .sb-score {
    flex: none;
    font-size: 24px;
    font-weight: 700;
    color: var(--ink);
  }

  .sb-meta {
    margin: 8px 0 0;
    font-size: 14px;
    color: var(--ink2);
  }

  .sb-why {
    display: grid;
    gap: 2px;
    margin: 6px 0 0;
    font-size: 13px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sb-h {
    margin: 22px 0 4px;
    font-size: 16px;
    font-weight: 600;
    color: var(--ink);
  }

  .sb-pos {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
  }

  .sb-pos > div {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .sb-pos .k {
    font-size: 13px;
    color: var(--ink3);
  }

  .sb-pos b {
    font-size: 24px;
    font-weight: 700;
    color: var(--ink);
  }

  .sb-pos .why {
    font-size: 13px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sb-tags {
    margin: 12px 0 0;
    font-size: 15px;
    color: var(--ink);
  }

  .sb-go {
    min-height: 48px;
    margin-top: 24px;
    border: 0;
    border-radius: var(--r-ctl);
    background: var(--ink);
    color: var(--bg);
    font: inherit;
    font-size: 16px;
    font-weight: 600;
    cursor: pointer;
  }

  .sb-go:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  @media (max-width: 760px) {
    .screener {
      gap: 8px;
    }

    .line {
      line-height: 1.4;
      margin-bottom: 0;
    }

    .note,
    .blank {
      line-height: 1.4;
    }
  }
</style>
