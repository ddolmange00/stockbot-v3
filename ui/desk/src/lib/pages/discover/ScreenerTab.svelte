<script lang="ts">
  /**
   * 종목 · 꿀종목(정민님 2026-11-03 03:4x L-3 — "매일 장에서 나온 S등급 애들 거따 쌓아가면 … 꿀종목은 종목 자체의 등급으로 판단 …
   * 셋업등급도 표시는 해줘야할듯"): 자동매매가 읽는 종목 등급이 S 로 나온 종목을 날마다 쌓아, 종목 등급 옆에 셋업(러너 카드) 등급 ·
   * 셋업 이름 · 진입선까지 거리(ATR)를 같이 보여 살 만한 자리인지 판단하게 한다. 셋업이 없으면 '셋업 없음'.
   * 원천 = `ui.screener.v1` `markets.<M>.discover`: 서버가 그 시장 종목 등급 배치 기록(`data/state/grade_inputs`)을 읽고 러너 사실
   * (최근 세션 카드 · 보유 · HOT 문서의 진입선 거리)을 겹친다. 행은 `/api/v1/screener/rows` 쪽으로 받는다(옛 서버면 주제 안 행).
   * 화면은 등급 · 점수 · 상태 · 카드 · 거리 · 셋업 유무를 만들지 않는다 — 서버 값을 옮기고, 거르기는 서버 행을 빼기만 한다(서버 순서 그대로).
   * 폰(≤ 760px): 종목마다 한 행(`PhoneRow` — 이름 · 코드 | "S 0.81", 회색 한 줄 = 셋업 · 진입 거리 · S 누적, 오늘 후보만 강조색). 누르면
   * 아래 시트에 데스크 표의 나머지 전부와 [종목 화면 열기]. 거름 = 시장 · 상태 칩 한 줄(누르는 높이 44px).
   * 10-27 폰 문법: 상태 칩 '전체'면 상태 묶음 머리 밑에 앞 5줄 + [더 보기](50줄씩), 상태 칩 하나면 그 묶음만 앞 12줄.
   */
  import type { DiscoverMarket, DiscoverRow, DiscoverTable, HoneyStatus, ScreenerRowsEnvelope } from '../../data/discover';
  import { HONEY_STATUSES, STOCK_GRADES } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { plainWords } from '../analysis/plainWords';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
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
    phoneLine,
    STATUS_LABEL,
    STATUS_SHORT,
    dateWord,
    entryCell,
    gradeCell,
    rowsOf,
    sCell,
    scoreWord,
    setupCell,
    statusCell,
    strategyWord,
  } from './discoverTable';

  $effect(() => demandTopics('discover-screener', ['screener']));

  const topic = $derived(desk.screener);
  const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });
  const nf3 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 3 });

  function share(value: unknown): string {
    return typeof value === 'number' && Number.isFinite(value) ? `${nf2.format(value * 100)}%` : '—';
  }

  /** 기준 줄의 툴팁 — 기록 기간 · 최신 기록 시각 · 등급 표 · 진입 거리 시각 · 기록된 종목 수(화면 줄에는 마지막 날과 등급 수만). */
  function asofTip(d: DiscoverTable): string {
    return [
      `종목 등급 배치 기록 ${dateWord(d.first_day)} ~ ${dateWord(d.last_day)}`,
      `최신 기록 ${d.produced_at ? kstStamp(d.produced_at, now.minute) : reasonText(d.reasons.produced_at)}`,
      `지금 등급 표 ${d.grade_table ?? reasonText(d.reasons.grade_table)}`,
      `진입선 거리 기준 ${d.hot_at ? kstStamp(d.hot_at, now.minute) : reasonText(d.reasons.hot_at)}`,
      `S 가 나온 종목 ${countText(d.counts.listed)} / 기록된 종목 ${countText(d.counts.names)}`,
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
  const STATUS_CHIPS: readonly StatusId[] = ['all', ...HONEY_STATUSES];

  // 행이 가벼워 50행씩(2,000행 한 번에 그리기 방지 — 10-11 감사 그대로).
  const STEP = 50;
  /** 폰 묶음마다 앞 몇 줄 — 묶음이 둘 이상이면 5(묶음 머리가 한 화면에 함께 보이게), 상태 칩 하나면 12. */
  const FIRST_GROUPED = 5;
  const FIRST_ALONE = 12;
  let status = $state<StatusId>('all');
  let limit = $state(STEP);
  /** 폰 — 묶음마다 펼친 줄 수(없으면 앞 몇 줄). */
  let shownBy = $state<Record<string, number>>({});
  let shownFor = '';
  $effect.pre(() => {
    const key = `${st.screenerMarket}|${status}`;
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
  /**
   * 마지막으로 받은 행 봉투 — 주제가 새 빌드를 이름 대면(행이 바뀌었을 때만, 서버가 행 내용으로 이름 붙임) 새 행을 받는 동안 직전 행을
   * 그대로 둔다(L-3: 받는 동안 골격으로 깜빡이던 것). 시장이 다르면 쓰지 않는다.
   */
  let lastRows = $state.raw<ScreenerRowsEnvelope | null>(null);
  $effect(() => {
    const env = rowsQ.state.env;
    if (env) lastRows = env;
  });
  /** 이 시장의 행 — 쪽으로 받은 것(처음 받는 중이면 null), 옛 서버면 주제 안 행. */
  function allRows(inTopic: readonly DiscoverRow[]): readonly DiscoverRow[] | null {
    if (!paged) return inTopic;
    const env = rowsQ.state.env ?? lastRows;
    return env && env.data.market === st.screenerMarket ? env.data.rows : null;
  }

  /** 계약에 맞지 않아 뺀 이 시장 행의 코드(주제 안 행 · 쪽으로 받은 행) — 사유 원문은 개발자 콘솔에. */
  function droppedCodes(market: DiscoverMarket): string[] {
    const inTopic = (topic.env?.data.row_defects ?? []).filter((x) => x.list.includes(`.markets.${market}.`));
    const pagedEnv = paged ? (rowsQ.state.env ?? lastRows) : null;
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
  /** 폰 시트에 연 종목(행 · 시장 · 그 시장의 지금 등급 표 — 행은 받은 그대로). 닫히는 동안에도 내용이 남게 열림과 따로 둔다. */
  let sheet = $state.raw<{ market: DiscoverMarket; row: DiscoverRow; table: string | null } | null>(null);
  let sheetOpen = $state(false);

  function openSheet(market: DiscoverMarket, row: DiscoverRow, table: string | null) {
    sheet = { market, row, table };
    sheetOpen = true;
  }

  /** 등급 수의 보이는 순서 — 사다리(S → C) 다음 등급 없음, 모르는 키는 뒤(서버 JSON 객체 키는 사전순일 수 있다). */
  const GRADE_ORDER = [...STOCK_GRADES, 'UNGRADED'] as readonly string[];
  const gradeRank = (k: string) => (GRADE_ORDER.includes(k) ? GRADE_ORDER.indexOf(k) : GRADE_ORDER.length);

  /** 지금 등급별 수 한 줄(서버 수). `UNGRADED` = 최신 배치 기록이 등급을 매기지 않은 종목. */
  function gradeText(d: DiscoverTable): string {
    const pairs = [...d.counts.grades].sort((a, b) => gradeRank(a[0]) - gradeRank(b[0]));
    return `지금 등급 ${pairs.map(([k, n]) => `${k === 'UNGRADED' ? '등급 없음' : k} ${countText(n)}`).join(' · ')}`;
  }

  /** 시트의 칸 — 종목 등급 · S 누적 · 셋업 · 진입까지 · 상태(값이 없으면 서버 사유를 값 자리에). */
  function sheetFacts(r: DiscoverRow, table: string | null): Fact[] {
    const g = gradeCell(r, table);
    const s = sCell(r);
    const c = setupCell(r);
    const e = entryCell(r);
    const sc = statusCell(r);
    return [
      { label: '종목 등급', value: `${g.text} · ${g.sub}${g.old ? ' · 옛 표' : ''}`, hint: g.tip },
      { label: 'S 누적', value: s.sub ? `${s.text} · ${s.sub}` : s.text },
      { label: '셋업', value: c.text === '—' ? null : [c.text, c.sub].filter(Boolean).join(' · '), why: c.tip, hint: c.text === '—' ? null : c.tip },
      { label: '진입까지', value: e.text === '—' ? null : [e.text, e.sub].filter(Boolean).join(' · '), why: e.tip },
      { label: '상태', value: sc.text === '—' ? null : sc.text, why: sc.tip },
    ];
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
            {@const rows = rowsOf(got ?? [], status)}
            {@const dropped = droppedCodes(market)}
            <!-- 요약 맨 위: 마지막 기록일 · 지금 등급 수(서버 수). 기록 기간 · 시각 · 표 · 거리 기준은 툴팁. -->
            {#if phone}
              <p class="line" use:tip={[asofTip(d), gradeText(d), d.gaps.length ? `값이 없는 칸 ${d.gaps.length}\n${gapsTip(d)}` : ''].filter(Boolean).join('\n')}>
                {#if d.last_day}{dateWord(d.last_day)}까지 종목 등급 S{:else}기록일 — {reasonText(d.reasons.last_day)}{/if}
              </p>
              <div class="pchips" role="group" aria-label="상태">
                {#each STATUS_CHIPS as s (s)}
                  <button type="button" class="pchip press" aria-pressed={status === s} onclick={() => (status = s)}>
                    <span>{s === 'all' ? '전체' : STATUS_SHORT[s]} <span class="tnum">{countText(statusCount(d, s))}</span></span>
                  </button>
                {/each}
              </div>
            {:else}
              <p class="line" use:tip={asofTip(d)}>
                {#if d.last_day}{dateWord(d.last_day)}까지 종목 등급 S 가 나온 종목{:else}기록일 — {reasonText(d.reasons.last_day)}{/if}
                <span class="dim"> · {gradeText(d)}</span>
              </p>

              <div class="chips" role="group" aria-label="상태">
                {#each STATUS_CHIPS as s (s)}
                  <button type="button" class="chip" aria-pressed={status === s} onclick={() => (status = s)}>
                    {s === 'all' ? '전체' : STATUS_LABEL[s]} <span class="tnum">{countText(statusCount(d, s))}</span>
                  </button>
                {/each}
              </div>
            {/if}

            <!-- 폰은 값이 없는 칸 수를 기준 줄의 툴팁으로(10-27 폰 문법 — 목록 위 사유 줄을 줄임), 받지 못한 종목 수는 그대로 보인다. -->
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
              <!-- 폰(10-27 폰 문법): 상태 묶음 머리(상태 칩 '전체'일 때) + 묶음마다 앞 몇 줄 + [더 보기]. 줄의 회색 말 = 셋업 · 진입 거리 · S 누적. -->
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
                      note={null}
                      label="{r.name ?? r.code} 자세히"
                      onopen={() => openSheet(market, r, d.grade_table)}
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
                      <th use:tip={'자동매매 관문이 읽는 종목 등급 — 최신 배치 기록의 등급 · 점수(0–1) · 범위 = 아는 항목 가중 ÷ 전체 가중'}>종목 등급</th>
                      <th use:tip={'배치 기록이 S 로 매긴 날 수 · 첫날~마지막 날'}>S 누적</th>
                      <th use:tip={'러너 최근 세션 카드 — A·B = 등급 · 점수 · 셋업, C·D = 글자만(점수 기록 없음)'}>셋업</th>
                      <th class="num" use:tip={'최신 완료 종가에서 진입선까지 — 일봉 ATR 배수(러너 계산, 가장 가까운 후보)'}>진입까지</th>
                      <th>상태</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each rows.slice(0, limit) as r (r.code)}
                      {@const g = gradeCell(r, d.grade_table)}
                      {@const s = sCell(r)}
                      {@const c = setupCell(r)}
                      {@const e = entryCell(r)}
                      {@const sc = statusCell(r)}
                      <tr>
                        <td class="who">
                          <button type="button" class="link" onclick={(ev) => openSymbol(ev, market, r)} use:tip={r.sector === null && r.reasons.sector ? `업종 — ${r.reasons.sector}` : null}>{r.name ?? r.code}</button>
                          <span class="dim mono"> {r.code}</span>
                          {#if r.sector}<span class="sub">{r.sector}</span>{/if}
                        </td>
                        <td class="grade" data-l="종목 등급" use:tip={g.tip}>
                          <b class="tnum">{g.text}</b>
                          <span class="sub">{g.sub}{#if g.old} · 옛 표{/if}</span>
                        </td>
                        <td class="since" data-l="S 누적">
                          <span class="tnum">{s.text}</span>
                          {#if s.sub}<span class="sub">{s.sub}</span>{/if}
                        </td>
                        <td class="state" data-l="셋업" use:tip={c.tip}>
                          <span class:dim={r.card_grade === null}>{c.text}</span>
                          {#if c.sub}<span class="sub">{c.sub}</span>{/if}
                        </td>
                        <td class="num" data-l="진입까지" use:tip={e.tip}>
                          <span class="tnum" class:dim={r.entry_atr === null}>{e.text}</span>
                          {#if e.sub}<span class="sub">{e.sub}</span>{/if}
                        </td>
                        <td class="state" data-l="상태" use:tip={sc.tip}>
                          <span class:dim={r.status === 'WAITING'}>{sc.text}</span>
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
              <p class="note">{d.last_day ? `${dateWord(d.last_day)}까지 기록에` : '이 기록에'} 종목 등급 S 가 나온 종목 없음</p>
            {/if}
          {:else}
            {@const why = plainWords(reasonText(m.discover_blank_reason))}
            <p class="blank" use:tip={why.raw}>{why.text}</p>
          {/if}
        </Section>

        <!-- 꼬리표 적중률 한 줄(화면 이름 = 꼬리표, 2026-11-02 화면 점검) -->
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

<!-- 폰 종목 시트: 데스크 표 한 행의 칸 전부 — 종목 등급 · S 누적 · 셋업 · 진입까지 · 상태. 값이 없는 칸은 서버 사유를 그 자리에. -->
{#if sheet}
  {@const r = sheet.row}
  {@const pl = phoneLine(r)}
  {@const mk = sheet.market}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label="{r.name ?? r.code} 자세히">
    {#snippet head()}
      <div class="sh">
        <span class="sh-line" class:accent={pl.accent}>{pl.text}</span>
        {#if r.strategy}<span class="sh-sub">{strategyWord(r.strategy)}</span>{/if}
      </div>
    {/snippet}
    <div class="sb">
      <div class="sb-top">
        <div class="sb-name">
          <h3>{r.name ?? r.code}</h3>
          <span class="sb-aside">{r.code}{#if r.sector} · {r.sector}{/if}</span>
        </div>
        <b class="sb-score tnum" use:tip={'종목 등급 · 점수(0–1)'}>{scoreWord(r)}</b>
      </div>
      {#if r.sector === null && r.reasons.sector}
        <p class="sb-why"><span>업종 — {r.reasons.sector}</span></p>
      {/if}
      <FactList facts={sheetFacts(r, sheet.table)} label="꿀종목 칸" />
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
    min-width: 760px;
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
   * 폰(≤ 760px): 표 대신 `PhoneRow` 목록 · 아래 시트. 상태 거름 칩은 누르는 높이 44px(면 칩 한 줄, 넘치면 그 줄만 옆으로 민다).
   * 글자는 13px 아래로 내리지 않는다.
   */
  .pchips {
    display: flex;
    gap: 6px;
    overflow-x: auto;
    scrollbar-width: none;
    margin: 0 calc(-1 * var(--gutter, 16px));
    padding: 0 var(--gutter, 16px);
  }

  .pchips::-webkit-scrollbar {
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

  .plist {
    display: grid;
    border-top: 1px solid var(--line);
  }

  /* 시트 — 머리(끄는 자리) = 셋업 한 줄 + 전략, 몸통 = 이름 · 종목 등급 → 칸(종목 등급 · S 누적 · 셋업 · 진입까지 · 상태) → [종목 화면 열기]. */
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

  .sb-why {
    display: grid;
    gap: 2px;
    margin: 6px 0 0;
    font-size: 13px;
    color: var(--ink3);
    overflow-wrap: anywhere;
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
