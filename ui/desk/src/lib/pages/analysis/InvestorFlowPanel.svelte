<script lang="ts">
  /**
   * 수급·가격 탭 첫 칸 — §23 국장 생산자 `investor_flow` 의 종목 일별 투자자 순매수(정산된 날만) + 장중 추정 가집계.
   * 값은 파일 원값(수량 = 주, 금액 = 단위 칸 그대로), 화면은 합계·비율을 만들지 않는다. 없으면 서버 사유(미장 = 공개 원천 없음).
   */
  import { NO_REASON } from '../../blank';
  import type { FlowBody } from '../../data/instrument';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import { numberText } from './view';

  let { body }: { body: FlowBody } = $props();

  const daily = $derived(body.investor_daily);
  const est = $derived(body.investor_estimate);
  const rows = $derived(daily ? [...daily.rows].reverse() : []);
  const qty = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}`);
  const unit = (u: string | null) => (u === 'KIS_TR_PBMN' ? '백만원' : u === 'KRW' ? '원' : (u ?? `단위 — ${NO_REASON}`));
</script>

<div class="panel">
  <p class="bh">
    <b>투자자 순매수(일별 · 정산분)</b>
    {#if daily}
      <span class="src" use:tip={`원천 ${daily.source ?? '—'}${daily.decomposed === false ? ' — 3분류 폴백(기관 분해 없음)' : ''}`}>{daily.through_session ?? '—'}까지 · 수량 주 · 금액 {unit(daily.value_unit)}</span>
    {/if}
  </p>
  {#if !daily || rows.length === 0}
    <Blank reason={body.investor_blank_reason} compact />
  {:else}
    <div class="scroll">
      <table>
        <caption class="visually-hidden">종목 투자자 순매수 — 행 = 날짜(최근 먼저)</caption>
        <thead>
          <tr><th scope="col">날짜</th><th scope="col" class="end">외국인</th><th scope="col" class="end">기관</th><th scope="col" class="end">개인</th><th scope="col" class="end">연기금</th><th scope="col" class="end">외국인 금액</th></tr>
        </thead>
        <tbody>
          {#each rows as r, i (r.date ?? i)}
            <tr>
              <th scope="row" class="tnum">{r.date ?? '—'}</th>
              <td class="end tnum">{qty(r.foreign_net_qty)}</td>
              <td class="end tnum">{qty(r.institution_net_qty)}</td>
              <td class="end tnum">{qty(r.individual_net_qty)}</td>
              <td class="end tnum">{qty(r.pension_net_qty)}</td>
              <td class="end tnum">{qty(r.foreign_net_value)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
  {#if est && est.rows.length}
    <p class="note" use:tip={est.basis ?? ''}>
      장중 추정 가집계 {est.session_date ?? '—'} — 확정치 아님 ·
      {#each est.rows as r, i (i)}{i ? ' · ' : ''}{r.slot ?? '?'}차 외국인 {qty(r.foreign_qty)} 기관 {qty(r.institution_qty)}{/each}
    </p>
  {/if}
</div>

<style>
  .panel {
    display: grid;
    gap: 8px;
    min-width: 0;
    padding: 12px 0;
    border-top: 1px solid var(--line);
  }

  .bh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  b {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .scroll {
    overflow-x: auto;
    min-width: 0;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    height: 28px;
    padding: 0 8px;
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  thead th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .end {
    text-align: right;
  }

  td {
    font-family: var(--f-mono);
    color: var(--ink2);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  /* 폰: 가로 스크롤 없이 — 연기금·외국인 금액 열은 접고(값은 PC), 날짜는 월.일. */
  @media (max-width: 640px) {
    th:nth-child(5),
    td:nth-child(5),
    th:nth-child(6),
    td:nth-child(6) {
      display: none;
    }

    th,
    td {
      padding: 0 4px;
    }
  }
</style>
