<script lang="ts">
  /**
   * E 오늘 일정 — ui.calendar.v1 행 중 `date == today_kst`(서버 KST 날짜) · 시장 선택으로 거른 것(서버 순서 = 시각순).
   * 위: 다음 발표 한 줄(발표 시각이 지금 뒤인 첫 행 — 남은 시간 · 시각 · 시장 · 제목, 받은 시각 − 브라우저 시계), 아래: 오늘 행 전부
   * (높이 고정 없음 · 제목은 줄바꿈). 행을 누르면 P-06.
   * 중요도는 생산자가 주지 않아 계약 공백(§15 D6).
   */
  import { desk } from '../../../data/client.svelte';
  import type { CalendarRow } from '../../../data/briefing';
  import { currentError } from '../../../data/protocol';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import SkTable from '../../../widgets/skeleton/SkTable.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { byMarket, generatedLine, nextRelease, remaining, sourcesLine, todayRows } from '../view';
  import Zone from '../Zone.svelte';
  import { calendarTitle, calendarValue, kstHm } from '../calendar';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'E';
  const topic = $derived(desk.calendar);
  /** 오늘 = 서버 `today_kst` 만(브라우저 날짜로 대신하지 않는다). 없으면 오늘 행을 고를 수 없다. */
  const today = $derived(topic.env?.data.today_kst ?? null);
  const rows = $derived(topic.env && today ? byMarket(todayRows(topic.env.data.rows, today), market) : []);
  const next = $derived(nextRelease(rows, now.ms));
  /** 칸 머리 = 원천 구획 상태(§15 state — 미장 · 국장 매크로 · 국장 실적 · 매크로 해석), 원천 절이 없으면 봉투 생성 시각. */
  const meta = $derived.by(() => {
    const env = topic.env;
    if (!env) return zoneMeta(ZONES[ID]);
    const extra = today ? `오늘 ${today} · ${rows.length}건` : 'today_kst 없음';
    return env.data.source_states.length ? sourcesLine(env.data.source_states, now.ms, extra) : generatedLine(env.generated_at, now.ms, extra);
  });
  const COLUMNS = [
    { label: '시각', width: '56px' },
    { label: '시장', width: '48px' },
    { label: '일정' },
    { label: '예상·발표', width: '104px', align: 'end' as const },
  ];

  function open(row: CalendarRow) {
    overlays.open('modal', { type: 'event', source: 'calendar', id: row.id });
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  <div class="stack">
    <!-- 다음 발표 한 줄(카드 없이) — 남은 시간을 크게, 무엇인지는 그 옆에. 목록은 아래 표가 전부 보인다. -->
    <div class="next">
      {#if topic.env === null && currentError(topic) === null}
        <Skeleton width="60%" height="16px" />
      {:else if next}
        {@const row = next.row}
        <button type="button" class="nx" onclick={() => open(row)}>
          <span class="k">다음 발표</span>
          <span class="left tnum">{remaining(next.at, now.ms)} 후</span>
          <span class="t"><span class="tnum">{kstHm(next.at)}</span> {row.market} · {calendarTitle(row)}</span>
        </button>
      {:else}
        <p class="none">오늘 남은 발표 없음</p>
      {/if}
    </div>
    <div class="list">
      <TopicBody state={topic} topic="calendar">
        {#snippet skeleton()}<SkTable caption="오늘 일정 — 시각순(KST)" columns={COLUMNS} rows={6} />{/snippet}
        {#snippet children(env)}
          {#if rows.length === 0}
            {#if env.data.blank_reason}
              <Blank reason={env.data.blank_reason} compact />
            {:else if today === null}
              <p class="none">서버 today_kst 없음 — 오늘 행을 고를 수 없음(받은 {env.data.rows.length}건)</p>
            {:else}
              <p class="none">오늘({today}) 행 0건 — 받은 {env.data.rows.length}건 중 날짜·시장이 맞는 행 없음</p>
            {/if}
          {:else}
            <table>
              <caption class="visually-hidden">오늘 일정 — 시각순(KST)</caption>
              <thead>
                <tr>{#each COLUMNS as c (c.label)}<th scope="col" class:end={c.align === 'end'} style:width={c.width}>{c.label}</th>{/each}</tr>
              </thead>
              <tbody>
                {#each rows as r, i (i)}
                  <tr>
                    <td class="tnum">{r.at ? kstHm(r.at) : '날짜만'}</td>
                    <td class="mkt">{r.market}</td>
                    <td class="title"><button type="button" class="link" onclick={() => open(r)}>{calendarTitle(r)}</button></td>
                    <td class="end tnum">{calendarValue(r)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        {/snippet}
      </TopicBody>
    </div>
    <ContractGap field="중요도" reason="생산자 중요도 미제공" compact />
  </div>
</Zone>

<style>
  .next {
    min-height: 44px;
    display: flex;
    align-items: center;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--line);
  }

  .nx {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 14px;
    text-align: left;
  }

  .nx .k {
    font: 500 11px / 1 var(--f-mono);
    letter-spacing: 0.18em;
    color: var(--ink3);
  }

  .nx .left {
    font: 500 22px / 1.1 var(--f-mono);
    color: var(--ink);
  }

  .nx .t {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .nx:hover .t {
    color: var(--ink);
  }
  .stack {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  @container (max-width: 380px) {
    .left {
      font-size: var(--fs-13);
    }
  }

  .none {
    color: var(--ink3);
  }

  /* 보드는 주제가 다 온 뒤 한 번에 바뀌므로(TodayBoard) 목록 높이를 고정하지 않는다 — 오늘 일정 전부가 보인다. */
  .list {
    min-width: 0;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
  }

  th,
  td {
    padding: 9px 8px;
    text-align: left;
    vertical-align: top;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .end {
    text-align: right;
  }

  .mkt {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .link {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
</style>
