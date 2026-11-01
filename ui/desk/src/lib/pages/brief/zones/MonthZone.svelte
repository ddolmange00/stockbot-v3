<script lang="ts">
  /**
   * E 일정 달력 — 오늘 일정 자리(2026-09-27 대표님: 오늘 일정은 핵심 이벤트로 합치고, 이 자리에 세션 달의 작은 달력). 일정이 있는
   * 날짜 아래 색 점(종류 = 서버 `kind` — 지표발표 · 실적발표 · 기타), 날짜를 누르면 그 날 목록 팝오버(CalendarDayPopover) →
   * [자세히 보기] = 캘린더·매크로 탭. 달 = 서버 `today_kst` 의 달(브라우저 날짜로 대신하지 않음), ‹ › 로 옮긴다.
   * 국장·미장 같은 깊이 — 국장 실적(`kr_earnings`)·지표(통계청 보도계획)와 미장 실적·지표가 같은 점으로 선다. 시장 선택으로만 거른다.
   * 2026-10-25(승인 시안 BriefPC 띠 5): 달력 아래 다가오는 일정 줄 — 서버 `today_kst` 다음 날부터 시각순 앞 6건(시각 · 이름 · 서버 중요도).
   * 행 → 이벤트 모달(P-06). 실적 예상치(컨센서스)가 있는 행 수도 한 줄로 밝힌다(값이 빠진 까닭은 캘린더 탭).
   */
  import type { CalendarRow } from '../../../data/briefing';
  import { tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { calendarTitle, kstHm } from '../calendar';
  import { desk } from '../../../data/client.svelte';
  import { currentError } from '../../../data/protocol';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import TextRow from '../../../widgets/TextRow.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import { DOT_LABEL, dayDotsLabel, dotKind, monthDots, type DayDots } from '../month';
  import { WEEKDAYS, byMarket, generatedLine, monthGrid, shiftMonth, sourcesLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const ID: ZoneId = 'E';
  const topic = $derived(desk.calendar);
  const today = $derived(topic.env?.data.today_kst ?? null);
  let shift = $state(0);
  const month = $derived(today ? shiftMonth(today.slice(0, 7), shift) : null);
  const grid = $derived(month ? monthGrid(month) : Array.from({ length: 35 }, () => null));
  const dots = $derived(month && topic.env ? monthDots(topic.env.data.rows, month, market) : new Map<string, DayDots>());
  const LEGEND = ['MACRO', 'EARNINGS'] as const;
  const title = $derived(month ? `${month.slice(0, 4)}년 ${Number(month.slice(5, 7))}월` : '달력');
  const failed = $derived(topic.env === null && currentError(topic) !== null);

  const meta = $derived.by(() => {
    const env = topic.env;
    if (!env) return zoneMeta(ZONES[ID]);
    const n = [...dots.values()].reduce((a, d) => a + d.total, 0);
    const extra = `${title} ${n}건`;
    return env.data.source_states.length ? sourcesLine(env.data.source_states, now.ms, extra) : generatedLine(env.generated_at, now.ms, extra);
  });

  /** 다가오는 일정 — 오늘(서버 today_kst) 뒤 날짜, 서버 날짜 · 시각순. */
  const upcoming = $derived.by((): CalendarRow[] => {
    const env = topic.env;
    if (!env || !today) return [];
    const key = (r: CalendarRow) => `${r.date ?? ''} ${r.at ?? ''}`;
    return byMarket(env.data.rows, market)
      .filter((r) => r.date !== null && r.date > today)
      .sort((a, b) => key(a).localeCompare(key(b)))
      .slice(0, 6);
  });
  const withExpected = $derived(topic.env ? byMarket(topic.env.data.rows, market).filter((r) => r.expected !== null).length : 0);
  const total = $derived(topic.env ? byMarket(topic.env.data.rows, market).length : 0);
  function openRow(row: CalendarRow) {
    overlays.open('modal', { type: 'event', source: 'calendar', id: row.id });
  }

  function openDay(event: MouseEvent, date: string) {
    overlays.open('popover', { type: 'calendarDay', date, market }, { anchor: event.currentTarget as HTMLElement });
  }
</script>

<!-- 폰 메인 = 다가오는 일정 3줄(승인 시안 Main), 달력 격자는 [전체 보기] 시트 · 캘린더. -->
<Zone id={ID} title={ZONES[ID].title} {meta} action={{ href: '/brief/calendar', label: '캘린더 →' }}>
  {#snippet body(brief)}
  <div class="mz">
    {#if !brief}
    <div class="mh">
      <span class="mt">{title}</span>
      <div class="nav" role="group" aria-label="달 옮기기">
        <button type="button" aria-label="이전 달" disabled={!month} onclick={() => (shift -= 1)}>‹</button>
        <button type="button" class="now" disabled={!month || shift === 0} onclick={() => (shift = 0)}>이번 달</button>
        <button type="button" aria-label="다음 달" disabled={!month} onclick={() => (shift += 1)}>›</button>
      </div>
    </div>
    <div class="grid" role="group" aria-label="{title} 일정">
      {#each WEEKDAYS as w, i (w)}<span class="wd" class:sun={i === 0} class:sat={i === 6}>{w}</span>{/each}
      {#each grid as d, i (i)}
        {#if d}
          {@const e = dots.get(d)}
          <button
            type="button"
            class="cell"
            class:today={d === today}
            class:past={today !== null && d < today}
            class:has={!!e}
            aria-label={dayDotsLabel(d, e)}
            onclick={(ev) => openDay(ev, d)}
          >
            <span class="num tnum">{Number(d.slice(8, 10))}</span>
            <span class="dots" aria-hidden="true">
              {#if e}{#each e.kinds as k (k)}<span class="dot k-{k.toLowerCase()}"></span>{/each}{/if}
            </span>
          </button>
        {:else if failed || month}
          <span class="cell blank" aria-hidden="true"></span>
        {:else}
          <span class="cell blank" aria-hidden="true"><Skeleton width="14px" height="10px" /></span>
        {/if}
      {/each}
    </div>
    <p class="legend">
      {#each LEGEND as k (k)}
        <span><span class="dot k-{k.toLowerCase()}" aria-hidden="true"></span>{DOT_LABEL[k]}</span>
      {/each}
    </p>
    {/if}
    {#if upcoming.length > 0 && viewport.narrow}
      <!-- 폰(2026-10-26 폰 문법) = 일정 이름 행(TextRow) · 회색 줄 = 날짜 시각 · 실적발표 · 중요도. 요약 3행, 시트 = 달력 + 6행. -->
      <div aria-label="다가오는 일정">
        {#each brief ? upcoming.slice(0, 3) : upcoming as r (r.id)}
          <TextRow
            title={calendarTitle(r)}
            line={[`${(r.date ? tradeDay(r.date) : '')}${r.at ? ` ${kstHm(r.at)}` : ''}`, dotKind(r.kind) === 'EARNINGS' ? DOT_LABEL.EARNINGS : null, r.importance ? say('importance', r.importance, r.importance) : null].filter(Boolean).join(' · ')}
            onopen={() => openRow(r)}
          />
        {/each}
      </div>
      {#if !brief && withExpected > 0}<p class="legend">예상치(컨센서스) 있는 일정 {withExpected} / {total}</p>{/if}
    {:else if upcoming.length > 0}
      <ul class="next" aria-label="다가오는 일정">
        {#each brief ? upcoming.slice(0, 3) : upcoming as r (r.id)}
          <li>
            <button type="button" class="ur" onclick={() => openRow(r)}>
              <span class="ud tnum">{(r.date ? tradeDay(r.date) : '')}{r.at ? ` ${kstHm(r.at)}` : ''}</span>
              <span class="ut">{calendarTitle(r)}{#if dotKind(r.kind) === 'EARNINGS'}{' ' + DOT_LABEL.EARNINGS}{/if}</span>
              <span class="ui">{r.importance ? say('importance', r.importance, r.importance) : ''}</span>
            </button>
          </li>
        {/each}
      </ul>
      {#if !brief && withExpected > 0}<p class="legend">예상치(컨센서스) 있는 일정 {withExpected} / {total}</p>{/if}
    {:else if topic.env && today}
      <p class="legend">다가오는 일정 없음</p>
    {/if}
  </div>
  {/snippet}
</Zone>

<style>
  .next {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .ur {
    display: grid;
    grid-template-columns: 88px minmax(0, 1fr) auto;
    gap: 8px;
    align-items: baseline;
    width: 100%;
    min-height: 32px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    text-align: left;
    font-size: var(--fs-14);
  }

  .ud,
  .ui {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ut {
    overflow-wrap: anywhere;
  }

  .ur:hover .ut {
    color: var(--pt);
  }

  .mz {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .mh {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .mt {
    font-size: var(--fs-14);
    font-weight: 400;
    color: var(--ink);
  }

  .nav {
    display: flex;
    gap: 2px;
  }

  .nav button {
    min-width: 26px;
    height: 24px;
    padding: 0 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
    border-radius: var(--r-chip);
  }

  .nav button:hover:not(:disabled) {
    background: var(--s2);
    color: var(--ink);
  }

  .nav button:disabled {
    color: var(--ink3);
    opacity: 0.5;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 2px;
  }

  .wd {
    text-align: center;
    font-size: 12px;
    color: var(--ink3);
    padding-bottom: 2px;
  }

  .sun {
    color: var(--up);
    opacity: 0.8;
  }

  .sat {
    color: var(--down);
    opacity: 0.8;
  }

  .cell {
    display: grid;
    justify-items: center;
    align-content: start;
    gap: 2px;
    height: 30px;
    padding-top: 4px;
    border-radius: var(--r-chip);
    font: 400 12px / 1.2 var(--f-mono);
    color: var(--ink2);
  }

  button.cell:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .cell.past {
    color: var(--ink3);
  }

  /* 오늘 = 잉크 면 + 바탕색 글자(TERDIEN 시안 달력). */
  .cell.today {
    background: var(--ink);
    color: var(--bg);
    font-weight: 600;
  }

  button.cell.today:hover {
    background: var(--ink);
    color: var(--bg);
  }

  .dots {
    display: flex;
    gap: 2px;
    height: 4px;
  }

  .dot {
    display: inline-block;
    width: 4px;
    height: 4px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .k-macro {
    background: var(--kind-macro);
  }

  .k-earnings {
    background: var(--kind-earnings);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .legend > span {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  /* 폰 시트의 달력 — 달 단추 · 날짜 칸 누름 높이 44px, 글자 13px 이상(2026-10-26 폰 문법). */
  @media (max-width: 760px) {
    .mt {
      font-size: var(--fs-16);
    }

    .nav button {
      min-width: 44px;
      height: 44px;
      font-size: var(--fs-aux);
    }

    .wd {
      font-size: var(--fs-aux);
    }

    .cell {
      height: 44px;
      padding-top: 8px;
      font-size: 14px;
    }

    .dots {
      height: 6px;
    }

    .dot {
      width: 6px;
      height: 6px;
    }
  }
</style>
