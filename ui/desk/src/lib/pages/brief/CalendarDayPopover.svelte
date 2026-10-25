<script lang="ts">
  /**
   * 일정 달력 날짜 팝오버(오늘 보드 E — 2026-09-27 대표님): 그 날 일정(ui.calendar.v1 행, 서버 순서)을 "〈이름〉 실적발표 ·
   * 〈지표〉 지표발표" 한 줄씩(색 점 = 종류), 행 → P-06, [자세히 보기] → 캘린더·매크로 탭(그 날짜를 골라 둔 채).
   */
  import { desk } from '../../data/client.svelte';
  import { say } from '../../glossary';
  import type { CalendarRow } from '../../data/briefing';
  import type { BriefMarket } from '../../router.svelte';
  import { router } from '../../router.svelte';
  import Popover from '../../shell/Popover.svelte';
  import { overlays, type OverlayEntry } from '../../shell/overlay.svelte';
  import { tabPath } from '../../nav';
  import { kstHm } from './calendar';
  import { calendarFocus } from './calendarFocus.svelte';
  import { dayItemLine, dayItems, dotKind } from './month';
  import { dayLabel } from './view';

  let { entry, date, market }: { entry: OverlayEntry; date: string; market: BriefMarket } = $props();

  const rows = $derived(desk.calendar.env ? dayItems(desk.calendar.env.data.rows, date, market) : []);

  function open(r: CalendarRow) {
    overlays.open('modal', { type: 'event', source: 'calendar', id: r.id });
  }

  function more() {
    calendarFocus.day = date;
    overlays.close(entry.id, false);
    router.navigate(tabPath('brief', 'calendar'));
  }
</script>

<Popover {entry} label="{dayLabel(date)} 일정" width={320}>
  <p class="head tnum">{dayLabel(date)}<span class="n">일정 {rows.length}</span></p>
  {#if rows.length === 0}
    <p class="none">{desk.calendar.env ? '이 날 일정 없음' : '일정을 아직 받지 않음'}</p>
  {:else}
    <ul class="items">
      {#each rows as r, i (i)}
        <li>
          <button type="button" class="it" onclick={() => open(r)}>
            <span class="dot k-{dotKind(r.kind).toLowerCase()}" aria-hidden="true"></span>
            <span class="t tnum">{r.at ? kstHm(r.at) : '날짜만'}</span>
            <span class="m">{r.market ? say('calendarRegion', r.market, r.market) : ''}</span>
            <span class="x">{dayItemLine(r)}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
  <div class="foot">
    <button type="button" class="more" onclick={more}>자세히 →</button>
  </div>
</Popover>

<style>
  .head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .n {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .none {
    margin-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .items {
    display: grid;
    margin-top: 8px;
    border-top: 1px solid var(--line);
  }

  .it {
    display: grid;
    grid-template-columns: 8px 44px 30px minmax(0, 1fr);
    align-items: baseline;
    gap: 8px;
    width: 100%;
    padding: 7px 2px;
    border-bottom: 1px solid var(--line);
    text-align: left;
    font-size: var(--fs-13);
  }

  .it:hover .x {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    transform: translateY(-1px);
    background: var(--ink3);
  }

  .k-macro {
    background: var(--kind-macro);
  }

  .k-earnings {
    background: var(--kind-earnings);
  }

  .t,
  .m {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .x {
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .foot {
    display: flex;
    justify-content: flex-end;
    margin-top: 10px;
  }

  .more {
    font-size: var(--fs-13);
    color: var(--ink2);
    border-bottom: 1px solid var(--line2);
  }

  .more:hover {
    color: var(--ink);
  }
</style>
