<script lang="ts">
  /**
   * 캘린더·매크로(§5.1 · §15) — 위: 날짜 띠(서버 `today_kst` 앞뒤 7일, 날짜별 건수 — 누르면 그 날 목록), 아래: 그 날의 시각순 목록
   * (서버 순서). 띠 밖 행은 "띠 밖 〈n〉건" + [전체 목록]으로 닿는다(지난 발표의 결과·해석까지 — §15 화면 규칙(검수 반영)).
   * 필터 = 시장(머리줄) · 실적만. 중요도는 생산자가 주지 않아 계약 공백 칸(D6). 행을 누르면 P-06.
   * 미장 지표는 설문 예상(survey_consensus)과 모델 예측(model_nowcast)을 다른 칸으로.
   */
  import { desk } from '../../data/client.svelte';
  import type { CalendarRow } from '../../data/briefing';
  import { currentError } from '../../data/protocol';
  import { now } from '../../now.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkTable from '../../widgets/skeleton/SkTable.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import { calendarInterp, calendarTitle, kstHm, withUnit } from './calendar';
  import Region from './Region.svelte';
  import RowDefects from './RowDefects.svelte';
  import TopicBody from './TopicBody.svelte';
  import { byMarket, countByDate, dayLabel, dayParts, generatedLine, outsideStrip, sourcesLine, STRIP_SPAN, stripDays } from './view';

  let { market }: { market: BriefMarket } = $props();

  let earningsOnly = $state(false);
  let showAll = $state(false);
  let picked = $state<string | null>(null);

  const LIST_ROWS = 10;
  /** 띠 칸 수(앞뒤 STRIP_SPAN 일 + 오늘) — 골격도 같은 수. */
  const STRIP_CELLS = STRIP_SPAN * 2 + 1;
  const COLUMNS = [
    { label: '시각(KST)', width: '84px' },
    { label: '시장', width: '56px' },
    { label: '지표·실적', width: '200px' },
    { label: '예상(설문)', width: '96px', align: 'end' as const },
    { label: 'nowcast', width: '84px', align: 'end' as const },
    { label: '발표', width: '84px', align: 'end' as const },
    { label: '이전(수정)', width: '104px', align: 'end' as const },
    { label: '해석' },
    { label: '반응', width: '64px', align: 'end' as const },
  ];
  /** 전체 목록은 날짜가 섞이므로 첫 칸 = 날짜·시각. */
  const ALL_COLUMNS = [{ label: '날짜·시각(KST)', width: '132px' }, ...COLUMNS.slice(1)];

  /** §8 패리티 "매크로 일정 [PARITY] 깊이 차이 표기" — 시장별 일정 출처의 깊이. */
  const DEPTH: Record<'KR' | 'US', string> = {
    KR: '국장 — 통계청 보도계획 기준',
    US: '미장 — 컨센서스·nowcast 포함',
  };
  const depth = $derived(market === 'all' ? `${DEPTH.KR} · ${DEPTH.US}` : DEPTH[market]);

  const topic = $derived(desk.calendar);
  /** 띠 머리 = 원천 구획 상태(§15 state), 원천 절이 없으면 봉투 생성 시각. */
  const line = $derived.by(() => {
    const env = topic.env;
    if (!env) return null;
    return env.data.source_states.length ? sourcesLine(env.data.source_states, now.ms) : generatedLine(env.generated_at, now.ms);
  });
  const failed = $derived(topic.env === null && currentError(topic) !== null);
  const today = $derived(topic.env?.data.today_kst ?? null);
  const days = $derived(today ? stripDays(today) : []);
  const scoped = $derived.by(() => {
    const rows = byMarket(topic.env?.data.rows ?? [], market);
    return earningsOnly ? rows.filter((r) => r.kind === 'EARNINGS') : rows;
  });
  const counts = $derived(countByDate(scoped, days));
  const outside = $derived(outsideStrip(scoped, days));
  const day = $derived(picked !== null && days.includes(picked) ? picked : today);
  const list = $derived(showAll ? scoped : day ? scoped.filter((r) => r.date === day) : []);
  const columns = $derived(showAll ? ALL_COLUMNS : COLUMNS);

  const v = (x: unknown, unit: unknown) => withUnit(x, unit) ?? '—';

  function previous(r: CalendarRow): string {
    if (!r.previous) return '—';
    const base = v(r.previous.value, r.unit);
    return r.previous.revised !== null && r.previous.revised !== undefined ? `${base} (수정 ${v(r.previous.revised, r.unit)})` : base;
  }

  function open(r: CalendarRow) {
    overlays.open('modal', { type: 'event', source: 'calendar', id: r.id });
  }

  function pickDay(d: string) {
    picked = d;
    showAll = false;
  }

  /** 좁은 화면에서 띠가 가로로 밀릴 때, 처음 그릴 때 오늘 칸이 보이게 둔다(스크롤 위치만 — 배치는 그대로). */
  function centerToday(node: HTMLElement, key: string | null) {
    const center = () => {
      const cell = node.querySelector<HTMLElement>('[data-today]');
      if (!cell || node.scrollWidth <= node.clientWidth) return;
      node.scrollLeft = cell.offsetLeft - (node.clientWidth - cell.offsetWidth) / 2;
    };
    requestAnimationFrame(center);
    return {
      update(next: string | null) {
        if (next !== key) {
          key = next;
          requestAnimationFrame(center);
        }
      },
    };
  }
</script>

<div class="cal">
  <section aria-labelledby="cal-week">
    <h2 id="cal-week" class="h">
      날짜 띠 — 오늘 앞뒤 {STRIP_SPAN}일 · 날짜별 건수{#if line}<span class="gen tone-{line.tone}" use:tip={line.tip}>{line.text}</span>{/if}
    </h2>
    <ol class="week" use:centerToday={today}>
      {#each Array.from({ length: STRIP_CELLS }, (_, i) => i) as i (i)}
        <li>
          {#if days[i]}
            {@const isToday = days[i] === today}
            {@const p = dayParts(days[i])}
            <button
              type="button"
              class="day"
              class:past={today !== null && days[i] < today}
              aria-pressed={!showAll && days[i] === day}
              aria-label="{dayLabel(days[i])}{isToday ? ' 오늘' : ''} · {counts[i]}건"
              data-today={isToday ? '' : undefined}
              onclick={() => pickDay(days[i])}
            >
              <span class="dl tnum">{p.md}<span class="wd">{p.wd}</span></span>
              <span class="n tnum">{counts[i]}</span>
              {#if isToday}<span class="today">오늘</span>{/if}
            </button>
          {:else if failed}
            <span class="day" aria-hidden="true"><span class="dl">—</span></span>
          {:else}
            <span class="day" aria-hidden="true">
              <Skeleton width="min(44px, 90%)" height="11px" />
              <Skeleton width="min(28px, 60%)" height="18px" />
            </span>
          {/if}
        </li>
      {/each}
    </ol>
  </section>

  <div class="bar">
    <div class="filters" role="group" aria-label="일정 필터">
      <ToggleChip label="실적만" pressed={earningsOnly} ontoggle={() => (earningsOnly = !earningsOnly)} />
      <ToggleChip label="전체 목록" pressed={showAll} ontoggle={() => (showAll = !showAll)} />
      <span class="out tnum">{#if topic.env}띠 밖 {outside}건{/if}</span>
    </div>
    <ContractGap field="중요도" reason="생산자 중요도 미제공" compact />
    <p class="note">{depth}</p>
  </div>

  <section aria-labelledby="cal-list">
    <h2 id="cal-list" class="visually-hidden">{showAll ? '전체 목록 — 서버 순서' : `시각순 목록${day ? ` — ${day}` : ''}`}</h2>
    <Region minHeight="calc(var(--row-h) * {LIST_ROWS + 1})">
      <TopicBody state={topic} topic="calendar">
        {#snippet skeleton()}<SkTable caption="일정 — 시각순(KST)" columns={COLUMNS} rows={LIST_ROWS} />{/snippet}
        {#snippet children(env)}
          {#if list.length === 0}
            {#if env.data.blank_reason}
              <Blank reason={env.data.blank_reason} compact />
            {:else if day === null && !showAll}
              <p class="none">서버 today_kst 없음 — 날짜 띠를 만들 수 없음(받은 {env.data.rows.length}건 · [전체 목록]으로 보기)</p>
            {:else}
              <p class="none">{showAll ? '전체' : day} 행 0건 — 받은 {env.data.rows.length}건 중 시장·실적 필터가 맞는 행 없음</p>
            {/if}
          {:else}
            <div class="scroll">
              <table>
                <caption class="visually-hidden">{showAll ? `일정 전체 ${list.length}건 — 서버 순서(발표 시각 → 날짜)` : `일정 — ${day} 시각순(KST)`}</caption>
                <thead>
                  <tr>{#each columns as c (c.label)}<th scope="col" class:end={c.align === 'end'} style:width={c.width}>{c.label}</th>{/each}</tr>
                </thead>
                <tbody>
                  {#each list as r, i (i)}
                    {@const interp = calendarInterp(r)}
                    <tr>
                      <td class="tnum">
                        {#if showAll}{r.date ? dayLabel(r.date) : '날짜 없음'}{r.at ? ` ${kstHm(r.at)}` : ''}{:else}{r.at ? kstHm(r.at) : '날짜만'}{/if}
                      </td>
                      <td class="mkt">{r.market}</td>
                      <td class="title"><button type="button" class="link" onclick={() => open(r)}>{calendarTitle(r)}</button></td>
                      <td class="end tnum">{r.expected ? v(r.expected.survey_consensus, r.unit) : '—'}</td>
                      <td class="end tnum">{r.expected ? v(r.expected.model_nowcast, r.unit) : '—'}</td>
                      <td class="end tnum">{v(r.actual, r.unit)}</td>
                      <td class="end tnum">{previous(r)}</td>
                      <td class="interp" use:tip={interp}>{interp ?? '—'}</td>
                      <td class="end">{r.reaction ? '관측' : '—'}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
          <RowDefects defects={env.data.row_defects} cuts={env.data.list_cuts} />
        {/snippet}
      </TopicBody>
    </Region>
  </section>
</div>

<style>
  .cal {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  /* 날짜 띠(15칸)가 페이지를 넓히지 않게 — 띠는 제 안에서 가로로 밀린다. */
  .cal > * {
    min-width: 0;
  }

  .h {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .gen {
    font-size: var(--fs-12);
    font-weight: 400;
  }

  .tone-warn {
    color: var(--warn);
  }

  .tone-crit {
    color: var(--crit);
  }

  /* 띠 = 가로 한 줄. 칸이 모자라면 띠 안에서만 가로로 밀린다(페이지 가로 넘침 0). */
  .week {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(72px, 1fr);
    gap: 6px;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scrollbar-width: thin;
    padding-bottom: 2px;
  }

  .day {
    position: relative;
    width: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: center;
    justify-items: start;
    gap: 6px;
    height: 76px;
    padding: 0 8px;
    overflow: hidden;
    text-align: left;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
    transition: border-color var(--dur-hover) var(--ease);
  }

  button.day:hover {
    border-color: var(--line2);
  }

  .day.past .n {
    color: var(--ink2);
  }

  /* 선택 = 테두리 색 + 날짜 밑줄(색에만 기대지 않는다). */
  .day[aria-pressed='true'] {
    border-color: var(--accent);
  }

  .day[aria-pressed='true'] .dl {
    color: var(--ink);
    text-decoration: underline;
    text-decoration-thickness: 2px;
    text-underline-offset: 3px;
  }

  .dl {
    max-width: 100%;
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .wd {
    margin-left: 4px;
  }

  .n {
    font: 600 var(--fs-18) / 1 var(--f-mono);
    color: var(--ink);
  }

  .today {
    position: absolute;
    right: 6px;
    bottom: 6px;
    font-size: 10px;
    line-height: 1;
    padding: 2px 4px;
    border-radius: 2px;
    color: var(--ink);
    background: var(--s3);
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  /* 폭 고정 — 건수가 와도 막대 줄바꿈이 바뀌지 않는다. */
  .out {
    display: inline-block;
    min-width: 88px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .note,
  .none {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .scroll {
    overflow-x: auto;
    min-width: 0;
  }

  table {
    width: 100%;
    min-width: max-content;
    border-collapse: collapse;
    table-layout: fixed;
  }

  th,
  td {
    height: var(--row-h);
    padding: 0 8px;
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  tbody tr:last-child td {
    border-bottom: 0;
  }

  .end {
    text-align: right;
  }

  .mkt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .interp {
    max-width: 320px;
    color: var(--ink2);
  }

  .link {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: left;
    color: var(--ink);
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .week {
      grid-auto-columns: 64px;
      gap: 4px;
    }

    .day {
      height: 64px;
      padding: 0 6px;
    }
  }
</style>
