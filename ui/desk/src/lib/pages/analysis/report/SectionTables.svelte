<script lang="ts">
  /**
   * 한 절의 배치 표와 빈 것의 원인 줄(`tableParts` 가 나눈 몫) — 절 값(G15 '지금 값')과 리포트 줄이 같은 모양으로 그린다.
   * 표 종류별 그리기는 ReportTable, 원인 말은 레지스트리(glossary-report `causeView` · `reportSay`).
   */
  import type { ReportEvidence } from '../../../data/companyReport';
  import { causeView, reportSay, reportTip } from '../../../glossary-report';
  import { tip } from '../../../shell/tooltip.svelte';
  import ReportTable from './ReportTable.svelte';
  import type { TableParts } from './sectionTables';

  let { parts, evidence, market }: { parts: TableParts; evidence: ReadonlyMap<string, ReportEvidence>; market: 'KR' | 'US' } = $props();
</script>

{#each parts.drawn as t (t.id)}
  <ReportTable table={t} {evidence} {market} />
{/each}

{#if parts.gaps.length > 0 || parts.lost.length > 0 || parts.missingInputs.length > 0}
  <ul class="gaps">
    {#each parts.gaps as g, i (i)}
      <li><span aria-hidden="true">○</span> {g.titles.join(', ')} — <span class:unknown={!g.cause.known} use:tip={g.cause.tip}>{g.cause.text}</span></li>
    {/each}
    {#each parts.lost as title, i (i)}
      <li><span aria-hidden="true">○</span> {title} — <span use:tip={'서버 응답의 이 표가 계약과 달라 화면이 뺌(형식 결함)'}>표를 읽지 못함</span></li>
    {/each}
    {#each parts.missingInputs as inp (inp.id)}
      {@const name = reportSay('input', inp.id)}
      {@const why = inp.cause ? causeView(inp.cause) : null}
      <li>
        <span aria-hidden="true">○</span>
        <span class:unknown={!name.known} use:tip={name.known ? null : reportTip(name)}>{name.text}</span> 없음
        {#if why}· <span class:unknown={!why.known} use:tip={why.tip}>{why.text}</span>{:else}· 원인 없음(서버가 원인을 싣지 않음){/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .gaps {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }
</style>
