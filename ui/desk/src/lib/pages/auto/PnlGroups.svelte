<script lang="ts">
  /**
   * 전략 · 셋업별 성과(시안 B, DESK-1101 §5-6 — 정민님 09-27 "어느 전략·관리가 나빴는지"): 고른 기간의 매도를 그 로트의 전략(핀의 관리
   * 전략) · 셋업(로트를 연 세션의 러너 후보 기록)으로 묶은 서버 집계 그대로 — 이름 · 매도 건수 · 승률 · 실현 · 평균 손익. 셋업을 가르지
   * 못한 매도는 서버 사유마다 한 줄(사람 로트 · 후보 기록 없음 …)로 건수와 함께 — 한 덩어리로 뭉뚱그리지 않는다. 폰 = 한 줄씩(PhoneRow).
   */
  import type { PnlStatsPeriod } from '../../data/runtimePnl';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { groupLines, headOf } from './pnlView';

  let { period, why, currency }: { period: PnlStatsPeriod | null; why: string | null; currency: string | null } = $props();

  type By = 'strategy' | 'setup';
  let by = $state<By>('strategy');
  const OPTIONS: readonly { id: By; label: string }[] = [
    { id: 'strategy', label: '전략' },
    { id: 'setup', label: '셋업' },
  ];
  const rows = $derived(period ? (by === 'strategy' ? period.by_strategy : period.by_setup) : null);
  const lines = $derived(rows ? groupLines(rows, by, currency) : []);
  const blank = $derived(period === null ? why : rows === null ? period.groups_blank_reason : null);
</script>

<div class="groups">
  <div class="tools">
    <Segmented label="묶음" options={OPTIONS} value={by} onchange={(b: By) => (by = b)} />
  </div>
  {#if rows === null}
    <p class="why" use:tip={blank}>{headOf(blank) ?? '집계 없음'}</p>
  {:else if lines.length === 0}
    <p class="why">이 기간에 매도가 없음</p>
  {:else if viewport.narrow}
    <div class="ph">
      {#each lines as l (l.key)}
        <PhoneRow title={l.name} line="매도 {l.sales} · 승률 {l.winRate}" value={l.realized} valueTone={l.realizedTone} note="평균 {l.avg}" noteTone={l.avgTone} />
      {/each}
    </div>
  {:else}
    <table class="t">
      <thead>
        <tr><th>{by === 'strategy' ? '전략' : '셋업'}</th><th>매도</th><th>승률</th><th>실현</th><th>평균 손익</th></tr>
      </thead>
      <tbody>
        {#each lines as l (l.key)}
          <tr>
            <td class="nm" use:tip={l.tip}>{l.name}{#if l.sub}<small>{l.sub}</small>{/if}</td>
            <td class="tnum">{l.sales}</td>
            <td class="tnum">{l.winRate}</td>
            <td class="tnum dir-{l.realizedTone ?? 'flat'}">{l.realized}</td>
            <td class="tnum dir-{l.avgTone ?? 'flat'}">{l.avg}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</div>

<style>
  .groups {
    display: grid;
    gap: var(--sp-8);
    min-width: 0;
  }

  .tools {
    display: flex;
    justify-content: flex-end;
  }

  .t {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14, 14px);
  }

  th {
    padding: 8px 10px;
    border-bottom: 1px solid var(--line);
    color: var(--ink3);
    font-size: var(--fs-12);
    font-weight: 500;
    text-align: right;
  }

  td {
    padding: 9px 10px;
    border-bottom: 1px solid var(--line2);
    text-align: right;
    white-space: nowrap;
  }

  th:first-child,
  td.nm {
    text-align: left;
  }

  td.nm {
    max-width: 0;
    width: 40%;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--ink);
  }

  td.nm small {
    display: block;
    overflow: hidden;
    color: var(--ink3);
    font-size: var(--fs-12);
    text-overflow: ellipsis;
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .why {
    margin: 0;
    padding: var(--sp-16) 0;
    border-top: 1px solid var(--line2);
    color: var(--ink2);
    font-size: var(--fs-14, 14px);
  }
</style>
