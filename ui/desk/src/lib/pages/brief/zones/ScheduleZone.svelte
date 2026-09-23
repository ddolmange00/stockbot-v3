<script lang="ts">
  /**
   * E 오늘 일정 — ui.calendar.v1 행 중 `date == today_kst`(서버 KST 날짜) · 시장 선택으로 거른 것(서버 순서 = 시각순).
   * 위: 다음 3건 남은 시간(발표 시각이 지금 뒤인 행, 받은 시각 − 브라우저 시계). 행을 누르면 P-06.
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
  import { byMarket, generatedLine, remaining, sourcesLine, todayRows, upcoming } from '../view';
  import Zone from '../Zone.svelte';
  import { calendarTitle, calendarValue, kstHm } from '../calendar';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'E';
  const topic = $derived(desk.calendar);
  /** 오늘 = 서버 `today_kst` 만(브라우저 날짜로 대신하지 않는다). 없으면 오늘 행을 고를 수 없다. */
  const today = $derived(topic.env?.data.today_kst ?? null);
  const rows = $derived(topic.env && today ? byMarket(todayRows(topic.env.data.rows, today), market) : []);
  const next = $derived(upcoming(rows, now.ms));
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
    <div class="countdown">
      <p class="sub">다음 3건</p>
      <ol>
        {#each [0, 1, 2] as i (i)}
          {@const row = next[i]}
          <li>
            {#if topic.env === null && currentError(topic) === null}
              <Skeleton width="80%" height="11px" /><Skeleton width="64px" height="16px" />
            {:else if row && row.at}
              <button type="button" class="cd" onclick={() => open(row)}>
                <span class="t">{calendarTitle(row)}</span>
                <span class="left tnum">{remaining(row.at, now.ms)}</span>
              </button>
            {:else}
              <span class="none">—</span>
            {/if}
          </li>
        {/each}
      </ol>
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
  .stack {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .sub {
    height: 18px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .countdown ol {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
  }

  .countdown li {
    display: grid;
    align-content: center;
    gap: 6px;
    height: 52px;
    padding: 0 10px;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    background: var(--bg);
    min-width: 0;
  }

  .cd {
    display: grid;
    gap: 4px;
    text-align: left;
    min-width: 0;
  }

  .t {
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* 남은 시간은 한 줄 — 카드 높이(52px)가 고정이라 접히면 넘친다. 좁은 칸(폰 전폭 · 반폭)에서는 글자를 한 단계 줄인다. */
  .left {
    min-width: 0;
    font: 600 var(--fs-15) / 1 var(--f-mono);
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  @container (max-width: 380px) {
    .left {
      font-size: var(--fs-13);
    }
  }

  .none {
    color: var(--ink3);
  }

  /* 골격(머리 + 6행)과 같은 높이의 창 — 일정이 많으면 안에서 스크롤. */
  .list {
    height: calc(var(--row-h) * 7);
    overflow: auto;
    min-width: 0;
  }

  table {
    width: 100%;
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
    position: sticky;
    top: 0;
    background: var(--s1);
  }

  .end {
    text-align: right;
  }

  .mkt {
    color: var(--ink3);
    font-size: var(--fs-12);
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
</style>
