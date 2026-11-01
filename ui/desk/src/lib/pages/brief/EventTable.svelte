<script lang="ts">
  /**
   * 이벤트 탭 목록 — 한 줄 표(2026-10-11 대표님 승인 D3, 레퍼런스 = TradingView News Flow 의 시각 · 종목 · 제목 · 출처 한 줄 표).
   * 행 = 시각 · 유형(시장) · 제목(원문 기반 해석이 있으면 그 아래 한 줄) · 출처. 해석이 없는 행의 공통 사유는 행마다 쓰지 않는다 —
   * 이벤트 탭 머리가 한 번 센다. 종목 칩은 상세(오른쪽 칸 · P-06)에. 행을 누르면 `onpick`(넓은 화면 = 오른쪽 칸, 좁은 화면 = P-06).
   * 서버 순서 그대로, 50건씩 그린다(더 보기).
   */
  import type { EventRow } from '../../data/briefing';
  import { kstHm, tradeDay } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { oneLine } from './event';
  import { EVENT_TYPE_LABEL } from './EventLine.svelte';
  import TextRow from '../../widgets/TextRow.svelte';

  let { rows, selected = null, onpick }: { rows: readonly EventRow[]; selected?: string | null; onpick: (e: EventRow) => void } = $props();

  const STEP = 50;
  let limit = $state(STEP);
  // 거르는 조건이 바뀌어 목록이 달라지면 처음 50건부터.
  let lastLen = 0;
  $effect.pre(() => {
    if (rows.length !== lastLen) limit = STEP;
    lastLen = rows.length;
  });

  /** 시각 칸 한 형식(초 없음) — 시각이 있으면 `11:20`(오늘) · `09.22 11:20`, 날짜만 있으면 `09.22`, 제출일만 있으면 `제출 09.22`. */
  const when = (e: EventRow) => (e.at ? kstHm(e.at, now.minute) : e.date ? tradeDay(e.date) : e.filed_date ? `제출 ${tradeDay(e.filed_date)}` : '시각 없음');
</script>

{#if viewport.narrow}
  <!-- 폰(2026-10-26 폰 문법 — 64px 시각 칸이 유형 글자와 겹치던 표 대신): 한 사건 = 제목 | 시각, 회색 한 줄 = 유형 · 시장 · 중요도 · 출처.
       해석 · 종목은 행을 누르면 여는 사건 모달(P-06). -->
  <div class="prows" aria-label="이벤트 — 최신 먼저">
    {#each rows.slice(0, limit) as e (e.id)}
      <TextRow
        title={e.title ?? '제목 없음'}
        line={[EVENT_TYPE_LABEL[e.type], e.market ? say('calendarRegion', e.market, e.market) : null, e.importance ? say('importance', e.importance, e.importance) : null, e.source?.name ?? null].filter(Boolean).join(' · ')}
        aside={when(e)}
        onopen={() => onpick(e)}
      />
    {/each}
  </div>
{:else}
<table class="tbl">
  <caption class="visually-hidden">이벤트 — 최신 먼저</caption>
  <thead>
    <tr><th scope="col" class="c-t">시각</th><th scope="col" class="c-k">유형</th><th scope="col">제목</th><th scope="col" class="c-s">출처</th></tr>
  </thead>
  <tbody>
    {#each rows.slice(0, limit) as e (e.id)}
      {@const said = oneLine(e.interpretation, e.reaction)}
      <tr class:sel={selected === e.id}>
        <td class="c-t tnum">{when(e)}</td>
        <td class="c-k">{EVENT_TYPE_LABEL[e.type]}{#if e.market}<span class="mkt"> · {e.market}</span>{/if}{#if e.importance}<span class="imp"> · {say('importance', e.importance, e.importance)}</span>{/if}</td>
        <td>
          <div class="h">
            <button type="button" class="title" aria-pressed={selected === e.id} onclick={() => onpick(e)}>{e.title ?? e.id}</button>
            {#if said}<span class="said">{said}</span>{/if}
          </div>
        </td>
        <td class="c-s">{e.source?.name ?? '—'}</td>
      </tr>
    {/each}
  </tbody>
</table>
{/if}
{#if rows.length > limit}
  <button type="button" class="more" onclick={() => (limit += STEP)}>더 보기 · {rows.length - limit}건 남음</button>
{/if}

<style>
  .tbl {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
    font-size: var(--fs-14);
  }

  th {
    text-align: left;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    padding: 0 8px 6px 0;
    border-bottom: 1px solid var(--line);
  }

  td {
    padding: 7px 8px 7px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: top;
    min-width: 0;
  }

  /* 시각 칸 = 고정 폭(가장 긴 `09.22 11:20` · `제출 09.22` 가 들어가고 오른쪽 여백이 남는다 — 옆 칸에 붙지 않게). */
  .c-t {
    width: 104px;
    padding-right: 12px;
    color: var(--ink3);
    font-size: var(--fs-13);
    white-space: nowrap;
    overflow: hidden;
  }

  .c-k {
    width: 104px;
    color: var(--ink2);
    font-size: var(--fs-13);
  }

  .c-s {
    width: 128px;
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .mkt,
  .imp {
    color: var(--ink3);
  }

  .h {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .title {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .title:hover {
    text-decoration: underline;
  }

  .said {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  tr.sel td {
    background: var(--s3);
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

  .more:hover {
    background: var(--s2);
  }

  /* 폰(≤760px)은 위 행 목록(TextRow)이 그린다 — [더 보기] 단추만 누름 높이 44px · 글자 13px 이상. */
  @media (max-width: 760px) {
    .prows {
      display: grid;
      min-width: 0;
    }

    .more {
      min-height: 44px;
      padding: 0 16px;
      font-size: var(--fs-14);
    }
  }

</style>
