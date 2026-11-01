<script lang="ts">
  /**
   * 날마다 실현 달력(시안 B) — 평일 다섯 칸 × 주. 칸 = 그날 실현(서버 `days[].realized`, 수수료 · 세금 뺀 값)과 판 종목 둘(서버
   * `realized.sales_days`), 색 = 부호(상승 빨강 · 하락 파랑), 진하기 = 그달 가장 큰 실현 대비. 매도 없는 세션 · 휴장 · 기록 범위 밖을
   * 가른다(0 과 빈칸을 섞지 않는다). 실현이 빈 날은 그 사유를 툴팁으로.
   */
  import type { PnlData } from '../../data/runtimePnl';
  import { tip } from '../../shell/tooltip.svelte';
  import { calendarMonths, calendarWeeks, moneyOf } from './pnlView';

  let { d }: { d: PnlData } = $props();

  const months = $derived(calendarMonths(d.days));
  let monthIdx = $state(0);
  const month = $derived(months[Math.min(monthIdx, Math.max(months.length - 1, 0))] ?? null);
  const weeks = $derived(month ? calendarWeeks(d, month) : []);
  const money = $derived(moneyOf(d.currency));
  const WEEKDAYS = ['월', '화', '수', '목', '금'];
  const monthTitle = (ym: string) => `${Number(ym.slice(0, 4))}년 ${Number(ym.slice(5, 7))}월`;
</script>

<div class="cal">
  {#if month === null}
    <p class="why">달력에 놓을 세션이 아직 없음</p>
  {:else}
    <div class="mn">
      <button type="button" class="nv press" aria-label="이전 달" disabled={monthIdx >= months.length - 1} onclick={() => monthIdx++}>◀</button>
      <span class="mt tnum">{monthTitle(month)}</span>
      <button type="button" class="nv press" aria-label="다음 달" disabled={monthIdx === 0} onclick={() => monthIdx--}>▶</button>
    </div>
    <div class="grid" role="group" aria-label="{monthTitle(month)} 날마다 실현손익">
      {#each WEEKDAYS as w (w)}<span class="wd" aria-hidden="true">{w}</span>{/each}
      {#each weeks as week, wi (wi)}
        {#each week as c, ci (`${wi}-${ci}`)}
          {#if c.kind === 'outside'}
            <span class="c out" aria-hidden="true">{#if c.day}<span class="dn">{c.day}</span>{/if}</span>
          {:else if c.kind === 'closed'}
            <span class="c closed"><span class="dn">{c.day}일</span><span class="v">휴장</span></span>
          {:else}
            <span
              class="c dir-{c.tone ?? 'flat'}"
              class:none={c.sells === 0}
              style:--w={c.weight}
              use:tip={c.realized === null ? c.why : c.names.length ? c.names.join(' · ') : null}
            >
              <span class="dn">{c.day}일{#if c.provisional}<span class="pv"> 진행 중</span>{/if}</span>
              {#if c.realized === null}
                <span class="v">—</span>
              {:else if c.sells === 0}
                <span class="v">매도 없음</span>
              {:else}
                <span class="v tnum">{money(c.realized, true)}</span>
                {#if c.names.length}<span class="nm">{c.names.join(' · ')}</span>{/if}
              {/if}
            </span>
          {/if}
        {/each}
      {/each}
    </div>
  {/if}
</div>

<style>
  .cal {
    display: grid;
    gap: var(--sp-8);
    min-width: 0;
  }

  .mn {
    display: flex;
    align-items: center;
    gap: var(--sp-8);
  }

  .mt {
    min-width: 7em;
    font-size: var(--fs-15, 15px);
    font-weight: 600;
    color: var(--ink);
    text-align: center;
  }

  .nv {
    min-width: 36px;
    min-height: 36px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
    font: inherit;
    font-size: var(--fs-13);
    cursor: pointer;
  }

  .nv:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: 4px;
  }

  .wd {
    padding: 0 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .c {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    min-height: 64px;
    padding: 6px 8px;
    border-radius: 4px;
    background: var(--s2);
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  /* 부호 색 위에 그달 크기 대비 진하기(12 % → 55 %) — 같은 두 색만 쓴다. */
  .c.dir-up {
    background: color-mix(in srgb, var(--up) calc(12% + var(--w) * 43%), var(--bg));
  }

  .c.dir-down {
    background: color-mix(in srgb, var(--down) calc(12% + var(--w) * 43%), var(--bg));
  }

  .c.none,
  .c.closed {
    background: var(--s2);
    color: var(--ink3);
  }

  .c.out {
    background: none;
    color: var(--ink3);
  }

  .dn {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pv {
    color: var(--ink2);
  }

  .v {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .c.none .v,
  .c.closed .v {
    color: var(--ink3);
  }

  .nm {
    overflow: hidden;
    color: var(--ink2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .why {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }
</style>
